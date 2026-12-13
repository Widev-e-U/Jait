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
use std::{future::Future, sync::Arc, time::Duration};

pub(crate) const MAX_RESTART_ATTEMPTS: i64 = 3;
pub(crate) const CHAT_RECOVERY_CONCURRENCY: usize = 2;
pub(crate) const THREAD_RECOVERY_CONCURRENCY: usize = 4;
const RECOVERY_INTERVAL: Duration = Duration::from_secs(15);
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
    tokio::join!(
        recover_periodically(&stopped, || routes.recover_interrupted_chats(&stopped)),
        recover_periodically(&stopped, || routes.recover_interrupted_threads(&stopped)),
    );
}

/// Start each kind immediately and skip that kind's periodic tick while its
/// own scan is still running. Another kind can recover during a long scan.
async fn recover_periodically<F, Sweep>(stopped: &ProcessCancellation, mut sweep: F)
where
    F: FnMut() -> Sweep,
    Sweep: Future<Output = ()>,
{
    let mut timer = tokio::time::interval(RECOVERY_INTERVAL);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while !stopped.is_cancelled() {
        tokio::select! {
            biased;
            _ = stopped.wait_cancelled() => return,
            _ = timer.tick() => {},
        }
        let active = sweep();
        tokio::pin!(active);
        loop {
            tokio::select! {
                biased;
                _ = &mut active => break,
                _ = timer.tick() => {},
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;

    #[tokio::test(start_paused = true)]
    async fn an_active_chat_scan_does_not_delay_thread_recovery_or_overlap_itself() {
        let stopped = ProcessCancellation::default();
        let finish_chat = Arc::new(Notify::new());
        let chats = Arc::new(AtomicUsize::new(0));
        let threads = Arc::new(AtomicUsize::new(0));
        let worker = tokio::spawn({
            let stopped = stopped.clone();
            let finish_chat = finish_chat.clone();
            let chats = chats.clone();
            let threads = threads.clone();
            async move {
                tokio::join!(
                    recover_periodically(&stopped, || async {
                        if chats.fetch_add(1, Ordering::Relaxed) == 0 {
                            finish_chat.notified().await;
                        }
                    }),
                    recover_periodically(&stopped, || async {
                        threads.fetch_add(1, Ordering::Relaxed);
                    }),
                );
            }
        });
        tokio::task::yield_now().await;
        assert_eq!(chats.load(Ordering::Relaxed), 1);
        assert_eq!(threads.load(Ordering::Relaxed), 1);
        for count in 2..=3 {
            tokio::time::advance(RECOVERY_INTERVAL).await;
            tokio::task::yield_now().await;
            assert_eq!(chats.load(Ordering::Relaxed), 1);
            assert_eq!(threads.load(Ordering::Relaxed), count);
        }
        finish_chat.notify_one();
        tokio::task::yield_now().await;
        assert_eq!(chats.load(Ordering::Relaxed), 1);
        tokio::time::advance(RECOVERY_INTERVAL).await;
        tokio::task::yield_now().await;
        assert_eq!(chats.load(Ordering::Relaxed), 2);
        assert_eq!(threads.load(Ordering::Relaxed), 4);
        stopped.cancel();
        worker.await.unwrap();
        tokio::time::advance(RECOVERY_INTERVAL).await;
        assert_eq!(chats.load(Ordering::Relaxed), 2);
        assert_eq!(threads.load(Ordering::Relaxed), 4);
    }
}
