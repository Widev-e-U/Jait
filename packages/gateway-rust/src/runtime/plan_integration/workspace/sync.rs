//! Concurrent writers keep private checkouts. Before the first gate, combine
//! disjoint changes in that checkout and pin the review head until all gates
//! and integration finish. A reader holds a shared lease on the review tree.
use super::{
    CHANGED, PlanIntegration, ProcessCancellation, Result, STOPPED, TaskClaims, Workspace, advance,
    check_stop, ensure_clean, linked, local_branch,
};
use git2::{FileMode, MergeOptions, Oid, Repository, Signature, Tree};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock};

const CONFLICT: &str =
    "The task conflicts with newer workflow changes. Inspect its private branch before retrying.";

#[derive(Default)]
pub(in crate::runtime::plan_integration) struct Reviews(Mutex<HashMap<String, Weak<Review>>>);
#[derive(Default)]
pub(super) struct Review {
    // Only advance after our own successful reference transaction. A change
    // made by another process during the run cannot become an approved base.
    pub(super) head: Mutex<Option<Oid>>,
    pub(super) access: Arc<RwLock<()>>,
}
impl Reviews {
    pub(super) fn acquire(&self, run: &str) -> Result<Arc<Review>> {
        let mut active = self.0.lock().map_err(|_| CHANGED)?;
        active.retain(|_, r| r.strong_count() != 0);
        if let Some(review) = active.get(run).and_then(Weak::upgrade) {
            return Ok(review);
        }
        let review = Arc::new(Review::default());
        active.insert(run.to_owned(), Arc::downgrade(&review));
        Ok(review)
    }
}

pub(crate) struct Verification {
    pub(crate) workspace: Workspace,
    _lease: OwnedRwLockWriteGuard<()>,
}

impl PlanIntegration {
    pub(crate) async fn before_checks(
        &self,
        mut workspace: Workspace,
        claims: TaskClaims,
        reported: Vec<String>,
        cancel: ProcessCancellation,
    ) -> Result<Verification> {
        if !workspace.writing {
            return Err(CHANGED);
        }
        let lease = tokio::select! {
            biased;
            _ = cancel.wait_cancelled() => return Err(STOPPED),
            guard = workspace.review.access.clone().write_owned() => guard,
        };
        let mutation = tokio::select! {
            biased;
            _ = cancel.wait_cancelled() => return Err(STOPPED),
            guard = self.mutations.clone().lock_owned() => guard,
        };
        tokio::task::spawn_blocking(move || {
            let _guard = mutation;
            check_stop(&cancel)?;
            workspace.synchronize(&claims, &reported, &cancel)?;
            Ok(Verification {
                workspace,
                _lease: lease,
            })
        })
        .await
        .map_err(|_| CHANGED)?
    }
}

fn changes(
    repo: &Repository,
    from: &Tree<'_>,
    to: &Tree<'_>,
) -> Result<BTreeMap<Vec<u8>, (Oid, FileMode)>> {
    let diff = repo
        .diff_tree_to_tree(Some(from), Some(to), None)
        .map_err(|_| CHANGED)?;
    let mut entries = BTreeMap::new();
    for delta in diff.deltas() {
        let file = delta.new_file();
        let path = file.path_bytes().ok_or(CHANGED)?.to_vec();
        entries.insert(path, (file.id(), file.mode()));
    }
    Ok(entries)
}

impl Workspace {
    /// Record the exact inspected tree on the private task branch. No merge,
    /// checkout, hook or external command decides which files get staged.
    pub(super) fn checkpoint(
        &self,
        task: &Repository,
        tree: Oid,
        message: &str,
        cancel: &ProcessCancellation,
    ) -> Result<Oid> {
        let parent = task.find_commit(self.task_head).map_err(|_| CHANGED)?;
        if parent.tree_id() == tree {
            return Ok(self.task_head);
        }
        let tree = task.find_tree(tree).map_err(|_| CHANGED)?;
        let sig = Signature::now("Jait workflow", "workflow@localhost").map_err(|_| CHANGED)?;
        let name = format!("refs/heads/{}", self.branch);
        check_stop(cancel)?;
        let oid = task
            .commit(Some(&name), &sig, &sig, message, &tree, &[&parent])
            .map_err(|_| CHANGED)?;
        let mut index = task.index().map_err(|_| CHANGED)?;
        index.read_tree(&tree).map_err(|_| CHANGED)?;
        index.write().map_err(|_| CHANGED)?;
        Ok(oid)
    }

    pub(super) fn synchronize(
        &mut self,
        claims: &TaskClaims,
        reported: &[String],
        cancel: &ProcessCancellation,
    ) -> Result<()> {
        let task = self.open()?;
        let latest = local_branch(&task, &self.integration_branch)?;
        if latest == self.base {
            return Ok(());
        }
        let review = linked(&self.checkout, &self.integration, &self.integration_branch)?;
        ensure_clean(&review)?;
        let scope = self.inspect(claims, reported)?;
        let common = task
            .find_commit(self.base)
            .and_then(|c| c.tree())
            .map_err(|_| CHANGED)?;
        let before = task.find_tree(scope.tree).map_err(|_| CHANGED)?;
        let tip = task.find_commit(latest).map_err(|_| CHANGED)?;
        let review_tree = tip.tree().map_err(|_| CHANGED)?;
        let expected = changes(&task, &common, &before)?;
        // Refuse to auto-reconcile overlapping files, even when Git could
        // merge their text. The worker did not inspect the newer version.
        let incoming = task
            .diff_tree_to_tree(Some(&common), Some(&review_tree), None)
            .map_err(|_| CHANGED)?;
        if incoming.deltas().any(|d| {
            d.new_file()
                .path_bytes()
                .is_none_or(|p| expected.contains_key(p))
        }) {
            return Err(CONFLICT);
        }
        let mut options = MergeOptions::new();
        options.fail_on_conflict(true).find_renames(false);
        let mut combined = task
            .merge_trees(&common, &before, &review_tree, Some(&options))
            .map_err(|_| CONFLICT)?;
        if combined.has_conflicts() {
            return Err(CONFLICT);
        }
        let new_tree = combined
            .write_tree_to(&task)
            .and_then(|id| task.find_tree(id))
            .map_err(|_| CHANGED)?;
        if changes(&task, &review_tree, &new_tree)? != expected {
            return Err(CONFLICT);
        }
        check_stop(cancel)?;
        if self.inspect(claims, reported)?.tree != scope.tree
            || local_branch(&review, &self.integration_branch)? != latest
        {
            return Err(CHANGED);
        }
        let work = self.checkpoint(
            &task,
            scope.tree,
            "Save scoped task changes before verification",
            cancel,
        )?;
        ensure_clean(&task)?;
        let merged = if work == self.base {
            latest
        } else {
            let saved = task.find_commit(work).map_err(|_| CHANGED)?;
            let sig = Signature::now("Jait workflow", "workflow@localhost").map_err(|_| CHANGED)?;
            task.commit(
                None,
                &sig,
                &sig,
                "Combine task with current workflow for verification",
                &new_tree,
                &[&saved, &tip],
            )
            .map_err(|_| CHANGED)?
        };
        advance(&task, &self.branch, work, merged, cancel)?;
        self.task_head = merged;
        self.base = latest;
        if self.inspect(claims, reported)?.tree != new_tree.id() {
            return Err(CHANGED);
        }
        Ok(())
    }
}
