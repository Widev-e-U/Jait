//! Test-only port of packages/gateway/src/services/orchestration/inert-workspaces.ts.
//!
//! Workspace double for tests that exercise scheduling, retries, halts or recovery
//! rather than git. Every task gets the same placeholder path, the scope is always
//! clean and nothing is merged. Git behaviour stays covered by owned-project
//! workspace tests. Production code deliberately keeps the concrete owned-Git
//! workspace and has no inert workspace path.

use std::{future::Future, pin::Pin};

pub const INERT_WORKSPACE_PATH: &str = "/inert/workspace";
pub const INERT_WORKSPACE_BRANCH: &str = "inert";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceLocation {
    pub path: String,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeResult {
    pub ok: bool,
    pub outside: Vec<String>,
    pub changed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationResult {
    pub integrated: bool,
    pub head: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRef {
    pub user_id: String,
    pub repo_id: Option<String>,
    pub run_id: String,
    pub task_id: String,
}

/// Mirrors the TS WorkspaceProvider surface used by scheduled/retried tasks.
pub trait WorkspaceProvider {
    /// Throws WorkspaceError when runs for this owner and repository cannot host isolated workspaces.
    fn assert_run_host(&self, user_id: &str, repo_id: Option<&str>);

    fn prepare_read<'a>(
        &'a self,
        reference: &'a WorkspaceRef,
    ) -> Pin<Box<dyn Future<Output = WorkspaceLocation> + Send + 'a>>;

    /// `protects` are paths inside `writes` the task must leave untouched.
    fn prepare_write<'a>(
        &'a self,
        reference: &'a WorkspaceRef,
        writes: &'a [String],
        protects: &'a [String],
    ) -> Pin<Box<dyn Future<Output = WorkspaceLocation> + Send + 'a>>;

    /// With `reported` (the worker's claimed changed files), the scope also fails on
    /// declared writes or reported files that git ignores, since they cannot be integrated.
    fn check_scope<'a>(
        &'a self,
        reference: &'a WorkspaceRef,
        path: &'a str,
        writes: &'a [String],
        protects: &'a [String],
        reported: &'a [String],
    ) -> Pin<Box<dyn Future<Output = ScopeResult> + Send + 'a>>;

    fn integrate<'a>(
        &'a self,
        reference: &'a WorkspaceRef,
        writes: &'a [String],
        message: &'a str,
        protects: &'a [String],
    ) -> Pin<Box<dyn Future<Output = IntegrationResult> + Send + 'a>>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InertWorkspaces;

impl WorkspaceProvider for InertWorkspaces {
    fn assert_run_host(&self, _user_id: &str, _repo_id: Option<&str>) {}

    fn prepare_read<'a>(
        &'a self,
        _reference: &'a WorkspaceRef,
    ) -> Pin<Box<dyn Future<Output = WorkspaceLocation> + Send + 'a>> {
        Box::pin(async {
            WorkspaceLocation {
                path: INERT_WORKSPACE_PATH.to_string(),
                branch: INERT_WORKSPACE_BRANCH.to_string(),
            }
        })
    }

    fn prepare_write<'a>(
        &'a self,
        _reference: &'a WorkspaceRef,
        _writes: &'a [String],
        _protects: &'a [String],
    ) -> Pin<Box<dyn Future<Output = WorkspaceLocation> + Send + 'a>> {
        Box::pin(async {
            WorkspaceLocation {
                path: INERT_WORKSPACE_PATH.to_string(),
                branch: INERT_WORKSPACE_BRANCH.to_string(),
            }
        })
    }

    fn check_scope<'a>(
        &'a self,
        _reference: &'a WorkspaceRef,
        _path: &'a str,
        _writes: &'a [String],
        _protects: &'a [String],
        _reported: &'a [String],
    ) -> Pin<Box<dyn Future<Output = ScopeResult> + Send + 'a>> {
        Box::pin(async {
            ScopeResult {
                ok: true,
                outside: Vec::new(),
                changed: Vec::new(),
            }
        })
    }

    fn integrate<'a>(
        &'a self,
        _reference: &'a WorkspaceRef,
        _writes: &'a [String],
        _message: &'a str,
        _protects: &'a [String],
    ) -> Pin<Box<dyn Future<Output = IntegrationResult> + Send + 'a>> {
        Box::pin(async {
            IntegrationResult {
                integrated: false,
                head: INERT_WORKSPACE_BRANCH.to_string(),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn inert_workspaces_match_the_typescript_fixture_contract() {
        let workspaces = InertWorkspaces;
        let reference = WorkspaceRef {
            user_id: "owner".to_string(),
            repo_id: None,
            run_id: "run".to_string(),
            task_id: "task".to_string(),
        };
        workspaces.assert_run_host(&reference.user_id, reference.repo_id.as_deref());
        assert_eq!(
            (reference.run_id.as_str(), reference.task_id.as_str()),
            ("run", "task")
        );
        assert_eq!(reference.repo_id, None);

        let writes = vec!["src".to_string()];
        let protects = vec!["src/owned".to_string()];
        let reported = vec!["src/ignored".to_string()];
        let expected_location = WorkspaceLocation {
            path: "/inert/workspace".to_string(),
            branch: "inert".to_string(),
        };
        assert_eq!(workspaces.prepare_read(&reference).await, expected_location);
        assert_eq!(
            workspaces
                .prepare_write(&reference, &writes, &protects)
                .await,
            expected_location
        );
        assert_eq!(
            workspaces
                .check_scope(
                    &reference,
                    "/inert/workspace",
                    &writes,
                    &protects,
                    &reported
                )
                .await,
            ScopeResult {
                ok: true,
                outside: Vec::new(),
                changed: Vec::new(),
            }
        );
        assert_eq!(
            workspaces
                .integrate(&reference, &writes, "task", &protects)
                .await,
            IntegrationResult {
                integrated: false,
                head: "inert".to_string(),
            }
        );

        // Usable as a provider double for scheduling/retry/recovery tests that never touch git.
        let provider: &dyn WorkspaceProvider = &workspaces;
        assert_eq!(
            provider.prepare_read(&reference).await.path,
            INERT_WORKSPACE_PATH
        );
    }

    #[tokio::test]
    async fn inert_workspace_results_are_independent_across_callers() {
        let provider: &dyn WorkspaceProvider = &InertWorkspaces;
        let first = WorkspaceRef {
            user_id: "owner-one".to_owned(),
            repo_id: None,
            run_id: "run-one".to_owned(),
            task_id: "task-one".to_owned(),
        };
        let second = WorkspaceRef {
            user_id: "owner-two".to_owned(),
            repo_id: None,
            run_id: "run-two".to_owned(),
            task_id: "task-two".to_owned(),
        };
        let writes = ["src".to_owned()];
        let protects = ["src/protected".to_owned()];
        let expected = WorkspaceLocation {
            path: INERT_WORKSPACE_PATH.to_owned(),
            branch: INERT_WORKSPACE_BRANCH.to_owned(),
        };

        let mut first_location = provider.prepare_write(&first, &writes, &protects).await;
        assert_eq!(first_location, expected);
        first_location.path = "mutated-by-caller".to_owned();
        first_location.branch = "mutated-by-caller".to_owned();

        let second_location = provider.prepare_read(&second).await;
        assert_eq!(second_location, expected);
        let clean = ScopeResult {
            ok: true,
            outside: Vec::new(),
            changed: Vec::new(),
        };
        let mut first_scope = provider
            .check_scope(
                &first,
                &first_location.path,
                &writes,
                &protects,
                &["src/outside".to_owned()],
            )
            .await;
        assert_eq!(first_scope, clean);
        first_scope.outside.push("mutated-by-caller".to_owned());
        first_scope.changed.push("mutated-by-caller".to_owned());

        assert_eq!(
            provider
                .check_scope(&second, &second_location.path, &writes, &protects, &[])
                .await,
            clean
        );
        assert_eq!(provider.prepare_write(&second, &[], &[]).await, expected);
        assert_eq!(
            provider.integrate(&second, &[], "unverified", &[]).await,
            IntegrationResult {
                integrated: false,
                head: INERT_WORKSPACE_BRANCH.to_owned(),
            }
        );
    }
}
