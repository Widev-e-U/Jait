//! Runs a prepared saved-goal gate: each saved check in order, through the
//! consent-aware executor, as a captured process in the pinned workspace.
//! Consent sees every command (hidden checks are hidden only from the model);
//! authority is revalidated before dispatch, periodically while running, and
//! again after process-pool admission, immediately before spawn.

use super::{
    chat_loop_guard::{LoopGuard, LoopGuardStore},
    preview_authority::{LocalPreviewScope, PinnedLocalWorkspace},
};
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::{
        AsyncSpawnCheck, ProcessCancellation, ProcessPool, ProcessRequest,
    },
    routes::auth::AuthState,
    security::{
        consent_executor::{
            ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolDelegate, ToolExecutionContext,
            ToolResult,
        },
        consent_manager::ConsentManager,
    },
    services::{
        chat_loops::{
            ChatLoopService, LoopGateCheckRun, LoopGatePlan, LoopGateRun, LoopRuntime,
            PreparedLoopCheck,
        },
        users::UserService,
    },
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    io,
    num::NonZeroU16,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const CANCELLED: &str = "The chat turn ended during loop verification.";
const UNAUTHORIZED: &str = "Gateway check workspace is no longer authorized";
const CHECK_DID_NOT_FINISH: &str = "The check did not finish before its deadline.";

fn check_did_not_finish(result: &ToolResult) -> bool {
    result.data.as_ref().is_some_and(|data| {
        data["yielded"].as_bool() == Some(true) || data["isBackground"].as_bool() == Some(true)
    })
}

pub(crate) struct CompletionSource {
    requested: PathBuf,
    workspace: PinnedLocalWorkspace,
    fingerprint: [u8; 32],
}

pub(crate) struct LoopGateRunner {
    database: DatabaseWorker,
    consent: ConsentManager,
    guards: LoopGuardStore,
    scope: LocalPreviewScope,
    processes: ProcessPool,
}

impl LoopGateRunner {
    pub(crate) fn new(auth: AuthState, consent: ConsentManager, guards: LoopGuardStore) -> Self {
        let scope = LocalPreviewScope::new(auth.clone(), guards.filesystem());
        Self {
            database: auth.worker(),
            consent,
            guards,
            scope,
            processes: ProcessPool::new(NonZeroU16::new(2).unwrap()),
        }
    }

    pub(crate) async fn capture_completion_source(
        &self,
        prepared: &PreparedLoopCheck,
        context_root: Option<&std::path::Path>,
        context_node: Option<&str>,
    ) -> Option<CompletionSource> {
        let requested = prepared.completion_workspace(context_root, context_node)?;
        let workspace = self
            .pin_completion_workspace(prepared, requested.clone())
            .await?;
        let fingerprint = self
            .guards
            .completion_source(&workspace.path, workspace.directory.clone())
            .await?;
        Some(CompletionSource {
            requested,
            workspace,
            fingerprint,
        })
    }

    pub(crate) async fn confirm_completion_source(
        &self,
        prepared: &mut PreparedLoopCheck,
        source: CompletionSource,
    ) {
        let stable = if prepared.may_need_completion_retry() {
            self.unchanged_completion_source(prepared, &source).await
        } else {
            None
        };
        prepared.attach_completion_source(source.workspace.binding, stable);
    }

    async fn pin_completion_workspace(
        &self,
        prepared: &PreparedLoopCheck,
        requested: PathBuf,
    ) -> Option<PinnedLocalWorkspace> {
        self.scope
            .pin(
                prepared.owner()?.to_owned(),
                prepared.session_id().to_owned(),
                requested,
            )
            .await
            .ok()
    }

    async fn unchanged_completion_source(
        &self,
        prepared: &PreparedLoopCheck,
        source: &CompletionSource,
    ) -> Option<[u8; 32]> {
        let current = self
            .pin_completion_workspace(prepared, source.requested.clone())
            .await?;
        if current.binding != source.workspace.binding
            || !source.workspace.matches(&current).ok()?
        {
            return None;
        }
        let fingerprint = self
            .guards
            .completion_source(&current.path, current.directory.clone())
            .await?;
        if fingerprint != source.fingerprint {
            return None;
        }
        let current = self
            .pin_completion_workspace(prepared, source.requested.clone())
            .await?;
        (current.binding == source.workspace.binding && source.workspace.matches(&current).ok()?)
            .then_some(fingerprint)
    }

    pub(crate) async fn run_gate(
        &self,
        prepared: &PreparedLoopCheck,
        plan: &LoopGatePlan,
        runtime_mode: RuntimeMode,
        cancellation: ProcessCancellation,
    ) -> Result<LoopGateRun, String> {
        let owner = prepared
            .owner()
            .filter(|owner| !owner.is_empty())
            .ok_or("Gateway checks need an authenticated goal owner")?
            .to_owned();
        let session_id = prepared.session_id().to_owned();
        if cancellation.is_cancelled() {
            return Err(CANCELLED.into());
        }
        let pinned = Arc::new(
            self.scope
                .pin(owner.clone(), session_id.clone(), plan.workspace.clone())
                .await
                .map_err(|_| "Checks need a gateway-local project directory".to_string())?,
        );
        let disabled: HashSet<String> = {
            let owner = owner.clone();
            self.database
                .run(move |db| {
                    Ok(UserService::new(db)
                        .get_settings(&owner)?
                        .disabled_tools
                        .into_iter()
                        .collect::<HashSet<String>>())
                })
                .await
                .map_err(|error| error.to_string())?
        };
        let (_, mut executor) = super::chat_tools::project_tools_with_terminals(
            &owner,
            &session_id,
            self.consent.clone(),
            super::chat_tools::ProjectToolOptions {
                disabled_tools: disabled,
                account_tool_db: Some(self.database.clone()),
                ..Default::default()
            },
        )?;
        Arc::get_mut(&mut executor)
            .expect("new gate executor")
            .set_effect_authority(Arc::new({
                let database = self.database.clone();
                let prepared = prepared.clone();
                let scope = self.scope.clone();
                let owner = owner.clone();
                let session_id = session_id.clone();
                let pinned = pinned.clone();
                move |context: &ToolExecutionContext| {
                    let database = database.clone();
                    let prepared = prepared.clone();
                    let scope = scope.clone();
                    let owner = owner.clone();
                    let session_id = session_id.clone();
                    let pinned = pinned.clone();
                    let root = context.project_root.clone();
                    Box::pin(async move {
                        revalidate(
                            &database,
                            &prepared,
                            &scope,
                            &pinned,
                            &owner,
                            &session_id,
                            &root,
                        )
                        .await
                    })
                }
            }));
        let delegate: ToolDelegate = {
            let processes = self.processes.clone();
            let database = self.database.clone();
            let prepared = prepared.clone();
            let scope = self.scope.clone();
            let owner = owner.clone();
            let session_id = session_id.clone();
            let pinned = pinned.clone();
            Arc::new(move |_name, input, context, _permit| {
                let processes = processes.clone();
                let database = database.clone();
                let prepared = prepared.clone();
                let scope = scope.clone();
                let owner = owner.clone();
                let session_id = session_id.clone();
                let pinned = pinned.clone();
                let command = input["command"].as_str().unwrap_or_default().to_owned();
                let timeout_ms = input["timeoutMs"].as_u64().unwrap_or(600_000);
                Box::pin(async move {
                    let request = ProcessRequest {
                        argv: vec!["/bin/sh".into(), "-c".into(), command],
                        cwd: pinned.directory.child_working_directory(),
                        environment: gate_environment(),
                        input: None,
                        timeout: Duration::from_millis(timeout_ms),
                        output_limit: 4 * 1024 * 1024,
                    };
                    let revalidate_check: Box<AsyncSpawnCheck> =
                        Box::new(move |_: &ProcessRequest| {
                            let database = database.clone();
                            let prepared = prepared.clone();
                            let scope = scope.clone();
                            let owner = owner.clone();
                            let session_id = session_id.clone();
                            let pinned = pinned.clone();
                            Box::pin(async move {
                                revalidate(
                                    &database,
                                    &prepared,
                                    &scope,
                                    &pinned,
                                    &owner,
                                    &session_id,
                                    &pinned.path,
                                )
                                .await
                                .map_err(|message| {
                                    io::Error::new(io::ErrorKind::PermissionDenied, message)
                                })
                            })
                        });
                    let result = processes
                        .run_captured_revalidated_async(
                            request,
                            context.cancellation.clone(),
                            revalidate_check.as_ref(),
                        )
                        .await;
                    Ok(match result {
                        Ok(result) => {
                            let mut text = String::from_utf8_lossy(&result.stdout).into_owned();
                            text.push_str(&String::from_utf8_lossy(&result.stderr));
                            let passed = result.exit_code == Some(0)
                                && !result.timed_out
                                && !result.cancelled;
                            ToolResult {
                                ok: passed,
                                message: if text.trim().is_empty() {
                                    format!(
                                        "Command completed (exit code {})",
                                        result
                                            .exit_code
                                            .map(|code| code.to_string())
                                            .unwrap_or_else(|| "unknown".into())
                                    )
                                } else {
                                    text.clone()
                                },
                                data: Some(json!({
                                    "output": text,
                                    "exitCode": result.exit_code,
                                    "timedOut": result.timed_out,
                                    "cancelled": result.cancelled,
                                    "truncated": result.truncated,
                                })),
                            }
                        }
                        Err(error) => {
                            ToolResult::message(false, format!("The check could not run: {error}"))
                        }
                    })
                })
            })
        };
        let mut results = Vec::with_capacity(plan.checks.len());
        for check in &plan.checks {
            if cancellation.is_cancelled() {
                return Err(CANCELLED.into());
            }
            let started = Instant::now();
            let timeout_ms = check.timeout_seconds.unwrap_or(600) * 1000;
            let context = ToolExecutionContext {
                user_id: owner.clone(),
                session_id: session_id.clone(),
                action_id: format!("loop-check-{}", uuid::Uuid::new_v4()),
                project_root: pinned.path.clone(),
                origin: ExecutionOrigin::Agent,
                runtime_mode,
                cancellation: cancellation.clone(),
                on_output: None,
                on_nested_event: None,
            };
            let outcome = executor
                .execute_with_delegate(
                    "terminal.run",
                    &json!({"command": check.command, "timeoutMs": timeout_ms}),
                    &context,
                    ExecuteOptions::default(),
                    &delegate,
                )
                .await;
            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let (passed, exit_code, detail) = match outcome {
                Ok(result) => {
                    if check_did_not_finish(&result) {
                        results.push(LoopGateCheckRun {
                            id: check.id.clone(),
                            criterion: check.criterion,
                            hidden: check.hidden,
                            passed: false,
                            exit_code: None,
                            duration_ms,
                            detail: CHECK_DID_NOT_FINISH.to_string(),
                        });
                        continue;
                    }
                    let exit_code = result
                        .data
                        .as_ref()
                        .and_then(|data| data["exitCode"].as_i64())
                        .and_then(|code| i32::try_from(code).ok());
                    let mut detail = result
                        .data
                        .as_ref()
                        .and_then(|data| data["output"].as_str())
                        .map(crate::text::js_trim)
                        .filter(|output| !output.is_empty())
                        .unwrap_or_else(|| crate::text::js_trim(&result.message))
                        .to_owned();
                    if result
                        .data
                        .as_ref()
                        .and_then(|data| data["timedOut"].as_bool())
                        == Some(true)
                        && !detail.contains("timed out")
                    {
                        if !detail.is_empty() && !detail.ends_with('\n') {
                            detail.push('\n');
                        }
                        detail.push_str(&format!(
                            "Command timed out after {timeout_ms}ms and was stopped"
                        ));
                    }
                    (result.ok && exit_code == Some(0), exit_code, detail)
                }
                Err(error) => (false, None, format!("The check could not run: {error}")),
            };
            results.push(LoopGateCheckRun {
                id: check.id.clone(),
                criterion: check.criterion,
                hidden: check.hidden,
                passed,
                exit_code,
                duration_ms,
                detail,
            });
        }
        if cancellation.is_cancelled() {
            return Err(CANCELLED.into());
        }
        let (guard_passed, guard_changed, guard_reason) = match self
            .guards
            .verify(
                pinned.path.clone(),
                pinned.directory.clone(),
                session_id.clone(),
                prepared.loop_id(),
                plan.guard.clone(),
            )
            .await
        {
            Ok(verification) => (
                verification.passed,
                verification.changed,
                verification.reason,
            ),
            Err(error) => (
                false,
                vec![],
                Some(if error.kind() == io::ErrorKind::TimedOut {
                    "Verifying protected test files timed out.".into()
                } else {
                    "Verifying protected test files failed. Ask the user to reset the goal checks."
                        .into()
                }),
            ),
        };
        Ok(LoopGateRun {
            results,
            guard_passed,
            guard_changed,
            guard_reason,
        })
    }

    /// Snapshot existing test files in the owner's pinned workspace for a
    /// newly created checked goal. The workspace identity is revalidated
    /// after capture, so a swapped directory never attaches a stale guard.
    pub(crate) async fn capture_guard(
        &self,
        owner: &str,
        session_id: &str,
        root: PathBuf,
    ) -> Result<LoopGuard, String> {
        let unavailable = "Checks need a gateway-local project directory";
        let workspace = self
            .scope
            .pin(owner.to_owned(), session_id.to_owned(), root.clone())
            .await
            .map_err(|_| unavailable.to_string())?;
        let store = self.guards.clone();
        let capture_root = workspace.path.clone();
        let directory = workspace.directory.clone();
        let session = session_id.to_owned();
        let guard =
            tokio::spawn(async move { store.capture(capture_root, directory, session).await })
                .await
                .map_err(|_| "Could not save the protected-file snapshot".to_string())?
                .map_err(|error| error.to_string())?;
        let current = self
            .scope
            .pin(owner.to_owned(), session_id.to_owned(), root)
            .await
            .map_err(|_| unavailable.to_string())?;
        if !workspace
            .matches(&current)
            .map_err(|_| unavailable.to_string())?
        {
            return Err(unavailable.into());
        }
        Ok(guard)
    }
}

async fn revalidate(
    database: &DatabaseWorker,
    prepared: &PreparedLoopCheck,
    scope: &LocalPreviewScope,
    pinned: &PinnedLocalWorkspace,
    owner: &str,
    session_id: &str,
    root: &std::path::Path,
) -> Result<(), String> {
    if root != pinned.path {
        return Err(UNAUTHORIZED.into());
    }
    let prepared = prepared.clone();
    database
        .run(move |db| {
            Ok(ChatLoopService::new(db, LoopRuntime::default()).revalidate_gate_review(&prepared))
        })
        .await
        .map_err(|error| error.to_string())??;
    let current = scope
        .pin(owner.to_owned(), session_id.to_owned(), root.to_owned())
        .await
        .map_err(|_| UNAUTHORIZED.to_string())?;
    if !pinned
        .matches(&current)
        .map_err(|_| UNAUTHORIZED.to_string())?
    {
        return Err(UNAUTHORIZED.into());
    }
    Ok(())
}

fn gate_environment() -> HashMap<String, String> {
    let mut environment = HashMap::new();
    for key in [
        "PATH", "HOME", "LANG", "LC_ALL", "LC_CTYPE", "USER", "LOGNAME",
    ] {
        if let Ok(value) = std::env::var(key) {
            environment.insert(key.to_owned(), value);
        }
    }
    environment
        .entry("PATH".to_owned())
        .or_insert_with(|| "/usr/local/bin:/usr/bin:/bin".to_owned());
    for (key, value) in [
        ("PAGER", "cat"),
        ("MANPAGER", "cat"),
        ("GIT_PAGER", "cat"),
        ("LESS", "-FRX"),
        ("EDITOR", "true"),
        ("VISUAL", "true"),
        ("GIT_EDITOR", "true"),
        ("GIT_MERGE_AUTOEDIT", "no"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("TERM", "dumb"),
    ] {
        environment.insert(key.to_owned(), value.to_owned());
    }
    environment
}

#[cfg(test)]
mod completion_retry_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::migrate_database,
        security::scoped_file::ScopedFileRoot,
        services::{
            chat_loops::attach_guard,
            projects::{CreateProject, ProjectService},
            sessions::{CreateSession, SessionService},
        },
    };
    use std::path::PathBuf;

    #[test]
    fn backgrounded_or_yielded_check_results_do_not_count_as_finished() {
        let finished = ToolResult {
            ok: true,
            message: "Command completed (exit code 0)".into(),
            data: Some(json!({"exitCode": 0, "output": "ok"})),
        };
        assert!(!check_did_not_finish(&finished));

        let yielded = ToolResult {
            ok: true,
            message: "Command started".into(),
            data: Some(json!({"exitCode": 0, "yielded": true})),
        };
        assert!(check_did_not_finish(&yielded));

        let background = ToolResult {
            ok: true,
            message: "Command started".into(),
            data: Some(json!({"exitCode": 0, "isBackground": true})),
        };
        assert!(check_did_not_finish(&background));
    }

    #[tokio::test]
    async fn gate_runs_checks_in_pinned_workspace_and_verifies_guard() {
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/loop-gate-fixtures")
            .join(uuid::Uuid::new_v4().to_string());
        let state_dir = parent.join("state");
        let workspace = parent.join("workspace");
        std::fs::create_dir_all(workspace.join("tests")).unwrap();
        std::fs::write(workspace.join("tests/original.txt"), "baseline\n").unwrap();
        let state_dir = state_dir.canonicalize().unwrap_or_else(|_| {
            std::fs::create_dir_all(&state_dir).unwrap();
            state_dir.canonicalize().unwrap()
        });
        let workspace = workspace.canonicalize().unwrap();

        let db = rusqlite::Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('owner','owner','fixture','now','now');",
        )
        .unwrap();
        let project = ProjectService::new(&db)
            .create(CreateProject {
                user_id: Some("owner".into()),
                title: Some("Gate fixture".into()),
                root_path: Some(parent.to_str().unwrap().into()),
                node_id: Some("gateway".into()),
                ..Default::default()
            })
            .unwrap();
        let session = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some("owner".into()),
                project_id: Some(project.id),
                project_path: Some(workspace.to_str().unwrap().into()),
                ..Default::default()
            })
            .unwrap()
            .id;
        let service = ChatLoopService::new(&db, LoopRuntime::default());
        service
            .goal(
                &session,
                Some(&json!("verify")),
                Some(&json!(["tests pass"])),
                Some("owner"),
            )
            .unwrap();
        db.execute(
            "UPDATE sessions SET metadata = json_set(metadata, '$.loop.workspaceRoot', ?1, '$.loop.checks', json(?2)) WHERE id=?3",
            rusqlite::params![
                workspace.to_str().unwrap(),
                json!([
                    {"id":"visible-1","source":"agent","command":"printf visible-out; printf x > marker.txt","criterion":0},
                    {"id":"hidden-1","source":"user","command":"printf hidden-secret; exit 3","hidden":true},
                    {"id":"silent-1","source":"agent","command":"printf ' '"}
                ])
                .to_string(),
                &session
            ],
        )
        .unwrap();
        let guards = LoopGuardStore::new(state_dir.clone());
        let guard = guards
            .capture(
                workspace.clone(),
                Arc::new(ScopedFileRoot::open_canonical(&workspace).unwrap()),
                session.clone(),
            )
            .await
            .unwrap();
        let metadata = SessionService::new(&db)
            .get(&session, Some("owner"))
            .unwrap()
            .unwrap()
            .metadata
            .unwrap();
        let metadata = attach_guard(&metadata, &guard).unwrap();
        db.execute(
            "UPDATE sessions SET metadata=?1 WHERE id=?2",
            rusqlite::params![&metadata, &session],
        )
        .unwrap();
        let revision = service
            .get(&session, Some("owner"))
            .unwrap()
            .unwrap()
            .revision;
        let input =
            json!({"outcome":"complete","revision":revision,"summary":"done","evidence":[]});
        let prepared = service
            .prepare_gate_review(&session, &input, "owner")
            .unwrap();
        let plan = prepared.gate_plan().unwrap();

        let auth = AuthState::new(db, "gate-test-secret".repeat(3)).unwrap();
        let runner = LoopGateRunner::new(auth, ConsentManager::default(), guards);
        let run = runner
            .run_gate(
                &prepared,
                &plan,
                RuntimeMode::FullAccess,
                ProcessCancellation::default(),
            )
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(workspace.join("marker.txt")).unwrap(),
            "x"
        );
        assert!(run.results[0].passed);
        assert_eq!(run.results[0].exit_code, Some(0));
        assert!(
            run.results[0].detail.contains("visible-out"),
            "{}",
            run.results[0].detail
        );
        assert!(!run.results[1].passed);
        assert_eq!(run.results[1].exit_code, Some(3));
        assert!(run.results[1].detail.contains("hidden-secret"));
        assert!(run.results[2].passed);
        assert_eq!(run.results[2].detail, "Command completed (exit code 0)");
        assert!(run.guard_passed, "{:?}", run.guard_reason);

        std::fs::write(workspace.join("tests/original.txt"), "changed\n").unwrap();
        let run = runner
            .run_gate(
                &prepared,
                &plan,
                RuntimeMode::FullAccess,
                ProcessCancellation::default(),
            )
            .await
            .unwrap();
        assert!(!run.guard_passed);
        assert_eq!(run.guard_changed, ["tests/original.txt"]);

        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[tokio::test]
    async fn capture_guard_snapshots_protected_files_for_the_owner() {
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/loop-gate-fixtures")
            .join(uuid::Uuid::new_v4().to_string());
        let state_dir = parent.join("state");
        let workspace = parent.join("workspace");
        std::fs::create_dir_all(workspace.join("tests")).unwrap();
        std::fs::write(workspace.join("tests/original.txt"), "baseline\n").unwrap();
        std::fs::write(workspace.join("src.txt"), "work\n").unwrap();
        let state_dir = state_dir.canonicalize().unwrap_or_else(|_| {
            std::fs::create_dir_all(&state_dir).unwrap();
            state_dir.canonicalize().unwrap()
        });
        let workspace = workspace.canonicalize().unwrap();

        let db = rusqlite::Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('owner','owner','fixture','now','now');",
        )
        .unwrap();
        let project = ProjectService::new(&db)
            .create(CreateProject {
                user_id: Some("owner".into()),
                title: Some("Capture fixture".into()),
                root_path: Some(parent.to_str().unwrap().into()),
                node_id: Some("gateway".into()),
                ..Default::default()
            })
            .unwrap();
        let session = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some("owner".into()),
                project_id: Some(project.id),
                project_path: Some(workspace.to_str().unwrap().into()),
                ..Default::default()
            })
            .unwrap()
            .id;
        let auth = AuthState::new(db, "gate-test-secret".repeat(3)).unwrap();
        let runner = LoopGateRunner::new(
            auth,
            ConsentManager::default(),
            LoopGuardStore::new(state_dir),
        );
        let guard = runner
            .capture_guard("owner", &session, workspace.clone())
            .await
            .unwrap();
        let value = serde_json::to_value(&guard).unwrap();
        assert_eq!(value["count"], 1, "{value}");
        assert!(
            value["digest"]
                .as_str()
                .is_some_and(|digest| !digest.is_empty())
        );
        assert_eq!(value["baseCommit"], serde_json::Value::Null);
        let err = match runner.capture_guard("other", &session, workspace).await {
            Ok(_) => panic!("another owner must not capture the guard"),
            Err(error) => error,
        };
        assert!(
            err.contains("Checks need a gateway-local project directory"),
            "{err}"
        );
        std::fs::remove_dir_all(&parent).unwrap();
    }
}
