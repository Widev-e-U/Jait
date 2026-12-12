//! Startup recovery for the execution sessions owned by this gateway.
use super::chat_store;
use crate::{
    execution::process_runner::ProcessCancellation,
    routes::{
        auth::{AuthState, Error},
        chat::ChatRoutes,
    },
    services::thread_recovery,
};
use std::{sync::Arc, time::Duration};

pub(crate) const MAX_RESTART_ATTEMPTS: i64 = 3;
pub(crate) const RECOVERY_CONCURRENCY: usize = 4;
pub(crate) const RECOVERY_PROMPT: &str = "The gateway process terminated during the previous turn. Continue the unfinished task from the saved conversation and current workspace state. Treat partial output and completed tool calls as progress; verify side effects before repeating actions. Check ongoing commands and existing helper threads before launching replacements. Finish the original task with a user-visible response.";

/// Finish the interruption records before admitting new messages.
pub(crate) async fn prepare(auth: &AuthState, owner: Arc<dyn Send + Sync>) -> Result<(), Error> {
    chat_store::reconcile_startup_owned(auth, owner.clone()).await?;
    let mut after = None;
    loop {
        let owner = owner.clone();
        let next = auth.with_database(move |db| {
            let _owner = owner;
            let tx = db.unchecked_transaction()?;
            let candidates = thread_recovery::list_local_restart_candidates(&tx, after.as_deref())?;
            for candidate in &candidates {
                let owned: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND user_id=? AND status='active')",
                    rusqlite::params![candidate.session_id, candidate.owner.id], |row| row.get(0),
                )?;
                if owned {
                    chat_store::record_interrupted_tools(&tx, &candidate.session_id)?;
                }
            }
            tx.commit()?;
            Ok(candidates.last().map(|candidate| candidate.thread_id.clone()))
        }).await?;
        let Some(next) = next else {
            return Ok(());
        };
        after = Some(next);
    }
}

pub(crate) async fn recover(routes: &ChatRoutes, stopped: ProcessCancellation) {
    while !stopped.is_cancelled() {
        tokio::join!(
            routes.recover_interrupted_chats(&stopped),
            routes.recover_interrupted_threads(&stopped),
        );
        tokio::select! {
            _ = stopped.wait_cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(15)) => {},
        }
    }
}
