//! Shared local dispatch policy. A wakeup is a hint, never a permission.
//! SQLite holds every deadline and generation. No model or connector runs here.
pub(crate) mod scheduler;

use rusqlite::{Connection, hooks::Action};
use std::sync::Arc;
use tokio::sync::{Notify, Semaphore};

pub const DECISIONS: usize = 4;
pub const EXECUTIONS: usize = 2;

#[derive(Clone)]
pub(crate) struct Background {
    pub reviews: Arc<Notify>,
    pub private: Arc<Notify>,
    pub decisions: Arc<Semaphore>,
    pub turns: Arc<Semaphore>,
    pub execution_limit: usize,
}

impl Default for Background {
    fn default() -> Self {
        let limit = |name, default| {
            std::env::var(name)
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|n| (1..=default).contains(n))
                .unwrap_or(default)
        };
        let execution_limit = limit("JAIT_AGENT_BACKGROUND_TURNS", EXECUTIONS);
        Self {
            reviews: Arc::new(Notify::new()),
            private: Arc::new(Notify::new()),
            decisions: Arc::new(Semaphore::new(limit(
                "JAIT_AGENT_BACKGROUND_DECISIONS",
                DECISIONS,
            ))),
            turns: Arc::new(Semaphore::new(execution_limit)),
            execution_limit,
        }
    }
}

impl Background {
    /// Installed once on the owned writer. A reader of either queue goes through
    /// that same lane, after the current transaction commits or rolls back. The
    /// hook never touches SQLite. A rollback can only cause a harmless reread.
    pub fn listen(&self, db: &mut Connection) -> rusqlite::Result<()> {
        let reviews = self.reviews.clone();
        let private = self.private.clone();
        db.update_hook(Some(
            move |_: Action, _: &str, table: &str, _: i64| match table {
                "agent_project_reviews" => reviews.notify_one(),
                "agent_work" | "agent_events" | "agent_subscriptions" => private.notify_one(),
                "agent_control" | "persona_agents" => {
                    reviews.notify_one();
                    private.notify_one();
                }
                _ => {}
            },
        ))?;
        Ok(())
    }
}

/// Count durable heavy turns inside admission's IMMEDIATE transaction. A
/// scheduled project Thread outlives the future which starts it. Interactive
/// work never needs a permit from this pool.
pub(crate) fn execution_room(db: &Connection, limit: usize) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT ((SELECT count(*) FROM agent_work WHERE state='running') +
          (SELECT count(*) FROM agent_threads t
             WHERE t.status IN ('running','idle')
               AND EXISTS(SELECT 1 FROM session_state c WHERE c.session_id=t.id AND c.key=?1))) < ?2",
         rusqlite::params![super::persona_self_check::PERSONA_SELF_CHECK_SCOPE,limit as i64],|r|r.get(0))
}
