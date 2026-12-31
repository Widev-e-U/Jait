//! Bind a chat decision to one checkout, target and set of workflow
//! references. The HTTP routes and chat share the same mutation lock.
use super::{CheckoutMode, IntegrationError, IntegrationView, PlanIntegration};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationReview {
    #[serde(flatten)]
    pub(crate) view: IntegrationView,
    checkout: PathBuf,
    branches: BTreeMap<String, String>,
    managed_worktrees: BTreeMap<String, String>,
}

impl PlanIntegration {
    pub(crate) async fn review(
        &self,
        run: &str,
        path: &Path,
    ) -> Result<IntegrationReview, IntegrationError> {
        use IntegrationError::{Git, Unavailable};
        let view = self.status(run, path).await?;
        let git = self.checkout(run, path, CheckoutMode::Inspect).await?;
        if git.root != path {
            return Err(Unavailable);
        }
        let prefix = format!("refs/heads/jait/wf/{run}/");
        let result = git
            .capture(
                &git.root,
                &[
                    "for-each-ref",
                    "--format=%(refname)%00%(objectname)%00%(worktreepath)",
                    &prefix,
                ],
            )
            .await?;
        if result.exit_code != Some(0) {
            return Err(Git);
        }
        let mut branches = BTreeMap::<String, String>::new();
        let mut managed_worktrees = BTreeMap::new();
        for row in std::str::from_utf8(&result.stdout)
            .map_err(|_| Git)?
            .lines()
        {
            let mut fields = row.split('\0');
            let name = fields
                .next()
                .filter(|s| s.starts_with(&prefix))
                .ok_or(Git)?;
            let oid = fields
                .next()
                .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit()))
                .ok_or(Git)?;
            let worktree = fields.next().ok_or(Git)?;
            if fields.next().is_some() {
                return Err(Git);
            }
            if !worktree.is_empty()
                && Path::new(worktree).parent() == Some(self.worktrees.join(run).as_path())
            {
                managed_worktrees.insert(worktree.to_string(), name.to_string());
            }
            branches.insert(name.into(), oid.into());
        }
        if branches.get(&format!("{prefix}integration")) != view.head.as_ref() {
            return Err(IntegrationError::Conflict(
                "The review branch changed during inspection.".into(),
            ));
        }
        Ok(IntegrationReview {
            view,
            checkout: git.root,
            branches,
            managed_worktrees,
        })
    }
}
impl IntegrationReview {
    pub(crate) fn matches(
        &self,
        path: &Path,
        head: &str,
        target: Option<&str>,
        target_head: &str,
    ) -> bool {
        self.checkout == path
            && self.view.head.as_deref() == Some(head)
            && self.view.target_branch.as_deref() == target
            && self.view.target_head.as_deref().unwrap_or_default() == target_head
    }
    pub(crate) fn includes_branch(&self, name: &str, oid: &str) -> bool {
        self.branches
            .get(&format!("refs/heads/{name}"))
            .is_some_and(|expected| expected == oid)
    }
    pub(crate) fn includes_worktree(&self, path: &str, name: &str, oid: &str) -> bool {
        self.managed_worktrees
            .get(path)
            .is_some_and(|expected| expected == name)
            && self
                .branches
                .get(name)
                .is_some_and(|expected| expected == oid)
    }
}
