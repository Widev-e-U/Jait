//! Async current-user existence checks backing the WebSocket hub authority.
//!
//! [`WsUserAuthority`] implements [`crate::ws::WsUserAuthorityCheck`], so the hub
//! consults it at upgrade admission, at identity binding/re-authentication and on
//! every protected dispatch. This is only an existence check, not token verification
//! or resource authority. It uses the shared worker's bounded mailbox and does not
//! cache results, so revocation takes effect on the next check.
//!
//! Fail-closed contract: empty IDs, zero deadlines, mailbox overload, worker errors
//! and deadlines that expire before the query returns all deny.
use std::time::Duration;

use crate::db::worker::DatabaseWorker;

#[derive(Clone)]
pub struct WsUserAuthority {
    database: DatabaseWorker,
    timeout: Duration,
}

pub(crate) struct NotificationSnapshot {
    pub notifications: Vec<serde_json::Value>,
    pub deliveries: Vec<serde_json::Value>,
}

impl WsUserAuthority {
    /// Use an existing worker and an explicit deadline for each check.
    pub fn new(database: DatabaseWorker, timeout: Duration) -> Self {
        Self { database, timeout }
    }

    pub(crate) async fn write_ui_state(
        &self,
        owner: String,
        session: String,
        key: String,
        value: serde_json::Value,
        on_write: impl FnOnce(&str, &str, &serde_json::Value) + Send + 'static,
    ) -> Result<Option<serde_json::Value>, crate::db::worker::DatabaseError> {
        self.database
            .run(move |db| {
                use crate::services::json_state::{SessionStateService, set_browser_state};
                if !set_browser_state(db, &owner, &session, key.clone(), value.clone())? {
                    return Ok(None);
                }
                on_write(&session, &key, &value);
                if key == "queued_messages" {
                    let mut state = SessionStateService::new(db)
                        .get(&session, Some(std::slice::from_ref(&key)))?;
                    return Ok(Some(state.remove(&key).unwrap_or_default()));
                }
                Ok(Some(value))
            })
            .await
    }

    pub(crate) async fn ui_state_snapshot(
        &self,
        owner: String,
        session: String,
        budget: usize,
    ) -> Option<serde_json::Value> {
        tokio::time::timeout(
            self.timeout,
            self.database.run(move |db| {
                Ok(crate::services::json_state::browser_state_snapshot(
                    db, &owner, &session, budget,
                )?)
            }),
        )
        .await
        .ok()?
        .ok()?
    }

    /// Queue the persisted state on the same worker as halt/resume so an
    /// older subscription snapshot cannot overtake a later state change.
    pub(crate) async fn publish_agent_control_snapshot(
        &self,
        owner: String,
        publish: impl FnOnce(crate::services::agent_control::AgentControlState) + Send + 'static,
    ) {
        let deadline = tokio::time::Instant::now() + self.timeout;
        let _ = tokio::time::timeout_at(
            deadline,
            self.database.run(move |db| {
                let state =
                    crate::services::agent_control::AgentControlService::new(db, &String::new)
                        .get_state(&owner)?;
                if tokio::time::Instant::now() < deadline {
                    publish(state);
                }
                Ok(())
            }),
        )
        .await;
    }

    /// Publish on the database worker so the snapshot and committed thread
    /// lifecycle events enter the socket queue in database order.
    pub(crate) async fn publish_thread_snapshot(
        &self,
        owner: String,
        publish: impl FnOnce(Vec<serde_json::Value>, bool) + Send + 'static,
    ) -> bool {
        const LIMIT: u32 = 10;
        let deadline = tokio::time::Instant::now() + self.timeout;
        let result = tokio::time::timeout_at(
            deadline,
            self.database.run(move |db| {
                let mut threads =
                    crate::routes::threads::list_owned_threads(db, &owner, LIMIT + 1)?;
                let has_more = threads.len() > LIMIT as usize;
                threads.truncate(LIMIT as usize);
                for thread in &mut threads {
                    if !matches!(
                        thread["prState"].as_str(),
                        Some("creating" | "open" | "closed" | "merged")
                    ) {
                        thread["prState"] = serde_json::Value::Null;
                    }
                }
                if tokio::time::Instant::now() < deadline {
                    publish(threads, has_more);
                }
                Ok(())
            }),
        )
        .await;
        // A timed-out job may already have enqueued a snapshot before its
        // response was scheduled, so only report a definite database failure.
        !matches!(result, Ok(Err(_)))
    }

    /// Resolve a paired-node credential against current ownership and user existence.
    pub async fn resolve_node(
        &self,
        token: &str,
    ) -> Option<crate::services::node_credentials::NodeIdentity> {
        if token.is_empty() || self.timeout.is_zero() {
            return None;
        }
        let token = token.to_owned();
        tokio::time::timeout(
            self.timeout,
            self.database.run(move |db| {
                Ok(
                    crate::services::node_credentials::NodeCredentialsService::new(Some(db))
                        .resolve_active(&token)?,
                )
            }),
        )
        .await
        .ok()?
        .ok()?
    }

    /// Queue the snapshot before this writer can process a later notification read.
    /// A failed lookup must not replace the client's state with an empty list.
    pub(crate) async fn publish_notification_snapshot(
        &self,
        user: String,
        publish: impl FnOnce(NotificationSnapshot, tokio::time::Instant) + Send + 'static,
    ) {
        if user.is_empty() || self.timeout.is_zero() {
            return;
        }
        let deadline = tokio::time::Instant::now() + self.timeout;
        let _ = tokio::time::timeout_at(
            deadline,
            self.database.run(move |db| {
                let states = crate::services::chat_notifications::ChatNotificationsService::new(
                    Some(crate::services::json_state::SessionStateService::new(db)),
                )
                .list(&user)?;
                let mut visible = Vec::with_capacity(states.len());
                for state in states {
                    let Some(session) = state["sessionId"].as_str() else {
                        continue;
                    };
                    if chat_accessible(db, &user, session)? {
                        visible.push(state);
                    }
                }
                let deliveries = crate::services::notification_delivery::visible(db, &user)?;
                if tokio::time::Instant::now() < deadline {
                    publish(
                        NotificationSnapshot {
                            notifications: visible,
                            deliveries,
                        },
                        deadline,
                    );
                }
                Ok(())
            }),
        )
        .await;
    }

    /// Mark the stored completion notification `id` of chat `session` read, as
    /// `notification.read` does in the reference. Only the notification's own user
    /// may clear it, and only its current id clears it.
    pub(crate) async fn read_chat_notification(
        &self,
        user: &str,
        session: &str,
        id: &str,
        on_read: impl FnOnce(String, String, serde_json::Value) + Send + 'static,
    ) -> ChatNotificationRead {
        if user.is_empty() || session.is_empty() || self.timeout.is_zero() {
            return ChatNotificationRead::Forbidden;
        }
        let runtime = tokio::runtime::Handle::current();
        let (user, session, id) = (user.to_owned(), session.to_owned(), id.to_owned());
        let result = tokio::time::timeout(
            self.timeout,
            self.database.run(move |db| {
                if !chat_accessible(db, &user, &session)? {
                    return Ok(ChatNotificationRead::Forbidden);
                }
                let mut store = crate::services::chat_notifications::ChatNotificationsService::new(
                    Some(crate::services::json_state::SessionStateService::new(db)),
                );
                let Some(entry) = store.get(&session)? else {
                    return Ok(ChatNotificationRead::Unchanged);
                };
                let mut state = entry["state"].clone();
                if entry["userId"].as_str() != Some(user.as_str())
                    || state["id"].as_str() != Some(id.as_str())
                    || state["read"].as_bool() != Some(false)
                {
                    return Ok(ChatNotificationRead::Unchanged);
                }
                state["read"] = serde_json::Value::Bool(true);
                store.set(&user, &state)?;
                // Once the write commits, losing the request must not lose the dismissal.
                Ok(ChatNotificationRead::Cleared(runtime.spawn(async move {
                    on_read(user, session, state);
                })))
            }),
        )
        .await;
        match result {
            Ok(Ok(read)) => read,
            // A timeout can race a committed read. Never publish a second time here.
            _ => ChatNotificationRead::Unchanged,
        }
    }

    pub(crate) async fn read_user_notification(
        &self,
        user: String,
        id: String,
        on_read: impl FnOnce(String, serde_json::Value) + Send + 'static,
    ) {
        let _ = tokio::time::timeout(
            self.timeout,
            read_user_delivery(&self.database, user, id, on_read),
        )
        .await;
    }

    /// Check current ownership through the same sessions table used by HTTP routes.
    pub async fn session_owned(&self, user_id: &str, session_id: &str) -> bool {
        self.check_session(user_id, session_id, |db, user, session| {
            Ok(crate::services::sessions::SessionService::new(db)
                .get(session, Some(user))?
                .is_some())
        })
        .await
    }

    /// A recursive event stream cannot prove the identity of removed or renamed entries.
    pub(crate) async fn can_read_filesystem_watch(&self, user: &str) -> bool {
        use crate::security::project_source_restrictions::ProjectSourceRestrictions;
        if user.is_empty() || self.timeout.is_zero() {
            return false;
        }
        matches!(
            tokio::time::timeout(
                self.timeout,
                ProjectSourceRestrictions::require_unrestricted_reads(&self.database, user),
            )
            .await,
            Ok(Ok(()))
        )
    }

    pub(crate) async fn virtual_consent_owner(
        &self,
        session_id: &str,
    ) -> Option<crate::security::control_access::VirtualConsentOwner> {
        let session_id = session_id.to_owned();
        tokio::time::timeout(
            self.timeout,
            self.database.run(move |db| {
                Ok(crate::security::control_access::virtual_consent_owner(
                    db,
                    &session_id,
                )?)
            }),
        )
        .await
        .ok()?
        .ok()?
    }

    pub(crate) async fn can_access_chat(&self, user_id: &str, session_id: &str) -> bool {
        self.check_session(user_id, session_id, chat_accessible)
            .await
    }

    async fn check_session(
        &self,
        user_id: &str,
        session_id: &str,
        lookup: fn(&rusqlite::Connection, &str, &str) -> rusqlite::Result<bool>,
    ) -> bool {
        if user_id.is_empty() || session_id.is_empty() || self.timeout.is_zero() {
            return false;
        }
        let user_id = user_id.to_owned();
        let session_id = session_id.to_owned();
        matches!(
            tokio::time::timeout(
                self.timeout,
                self.database
                    .run(move |db| Ok(lookup(db, &user_id, &session_id)?))
            )
            .await,
            Ok(Ok(true))
        )
    }

    pub(crate) async fn can_receive_project_activity(&self, user: &str, project: &str) -> bool {
        let user = user.to_owned();
        let project = project.to_owned();
        matches!(
            tokio::time::timeout(
                self.timeout,
                self.database.run(move |db| {
                    Ok(crate::services::projects::ProjectService::new(db)
                        .can_receive_activity(&project, &user)?)
                })
            )
            .await,
            Ok(Ok(true))
        )
    }

    /// Returns true only when the exact ID is present and the check completes
    /// successfully before the deadline. Invalid IDs, overload and errors deny.
    pub async fn user_exists(&self, user_id: &str) -> bool {
        if user_id.is_empty() || self.timeout.is_zero() {
            return false;
        }
        let user_id = user_id.to_owned();
        matches!(
            tokio::time::timeout(
                self.timeout,
                self.database.run(move |db| {
                    Ok(db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM users WHERE id = ?1)",
                        [&user_id],
                        |row| row.get::<_, bool>(0),
                    )?)
                }),
            )
            .await,
            Ok(Ok(true))
        )
    }
}

/// Shared by the mobile route and WebSocket reads. Keep the write cancellable
/// until dispatch. Only a changed receipt schedules work on the caller's runtime.
pub(crate) async fn read_user_delivery(
    database: &DatabaseWorker,
    user: String,
    id: String,
    on_read: impl FnOnce(String, serde_json::Value) + Send + 'static,
) -> Result<(), crate::db::worker::DatabaseError> {
    use crate::services::notification_delivery;
    let runtime = tokio::runtime::Handle::current();
    let delivery = database
        .run(move |db| {
            if !notification_delivery::read(db, &user, &id)? {
                return Ok(None);
            }
            Ok(Some(runtime.spawn(async move {
                on_read(user, notification_delivery::receipt(&id));
            })))
        })
        .await?;
    if let Some(task) = delivery {
        // Dropping this wait detaches the post-commit delivery.
        let _ = task.await;
    }
    Ok(())
}

/// Outcome of a `notification.read` request.
#[derive(Debug)]
pub(crate) enum ChatNotificationRead {
    /// The chat is not the reader's, or no longer exists.
    Forbidden,
    /// Nothing to clear: unknown, stale, foreign or already read.
    Unchanged,
    /// Delivery already scheduled by the committing job.
    Cleared(tokio::task::JoinHandle<()>),
}

/// The reference's `canAccessSession`: the chat exists, is the user's, and is not deleted.
fn chat_accessible(db: &rusqlite::Connection, user: &str, session: &str) -> rusqlite::Result<bool> {
    Ok(crate::services::sessions::SessionService::new(db)
        .get(session, Some(user))?
        .is_some_and(|record| record.status.as_deref() != Some("deleted")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::num::NonZeroU16;
    use tokio::sync::oneshot;

    fn worker(schema: bool) -> DatabaseWorker {
        let db = Connection::open_in_memory().unwrap();
        if schema {
            db.execute_batch(
                "CREATE TABLE users (id TEXT PRIMARY KEY); INSERT INTO users VALUES ('alice');",
            )
            .unwrap();
        }
        DatabaseWorker::new(db, NonZeroU16::new(1).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn exact_existence_and_revocation() {
        let db = worker(true);
        let authority = WsUserAuthority::new(db.clone(), Duration::from_secs(2));
        assert!(authority.user_exists("alice").await);
        assert!(!authority.user_exists("Alice").await);
        assert!(!authority.user_exists("' OR 1=1 --").await);
        assert!(!authority.user_exists("").await);
        db.run(|db| {
            db.execute("DELETE FROM users WHERE id = ?1", ["alice"])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(!authority.user_exists("alice").await);
        db.shutdown().await.unwrap();
        assert!(!authority.user_exists("alice").await);
    }

    #[tokio::test]
    async fn node_identity_requires_live_user_owner_and_credential() {
        let db = worker(true);
        let token = db.run(|db| {
            db.execute_batch("CREATE TABLE nodes(node_id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE node_credentials(token_hash TEXT PRIMARY KEY, node_id TEXT, user_id TEXT, created_at TEXT); INSERT INTO nodes VALUES('n','alice');")?;
            Ok(crate::services::node_credentials::NodeCredentialsService::new(Some(db))
                .issue("n", "alice")?.unwrap())
        }).await.unwrap();
        let authority = WsUserAuthority::new(db.clone(), Duration::from_secs(2));
        assert_eq!(authority.resolve_node(&token).await.unwrap().node_id, "n");
        db.run(|db| {
            db.execute("UPDATE nodes SET user_id='other'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(authority.resolve_node(&token).await.is_none());
        db.run(|db| {
            db.execute("UPDATE nodes SET user_id='alice'", [])?;
            db.execute("DELETE FROM users WHERE id='alice'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(authority.resolve_node(&token).await.is_none());
        db.run(|db| {
            db.execute("INSERT INTO users VALUES('alice')", [])?;
            db.execute("DELETE FROM node_credentials", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(authority.resolve_node(&token).await.is_none());
        db.shutdown().await.unwrap();
    }

    /// A job cancelled by its caller stays in the bounded mailbox until the worker thread pops it,
    /// and the worker pops it only after the running job has responded. Wait for the mailbox to
    /// drain before the next database job, or that job is refused as busy.
    async fn wait_for_mailbox_drain(db: &DatabaseWorker) {
        for _ in 0..1_000 {
            if db.queued_jobs() == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("worker mailbox did not drain the cancelled job");
    }

    #[tokio::test]
    async fn node_resolution_timeout_and_database_failure_deny() {
        let db = worker(true);
        let token = db.run(|db| {
            db.execute_batch("CREATE TABLE nodes(node_id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE node_credentials(token_hash TEXT PRIMARY KEY, node_id TEXT, user_id TEXT, created_at TEXT); INSERT INTO nodes VALUES('n','alice');")?;
            Ok(crate::services::node_credentials::NodeCredentialsService::new(Some(db))
                .issue("n", "alice")?.unwrap())
        }).await.unwrap();
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let blocking_db = db.clone();
        let blocking = tokio::spawn(async move {
            blocking_db
                .run(move |db| {
                    let _ = started_tx.send(());
                    release_rx.recv_timeout(Duration::from_secs(5))?;
                    db.execute("DELETE FROM node_credentials", [])?;
                    Ok(())
                })
                .await
        });
        started_rx.await.unwrap();
        let short = WsUserAuthority::new(db.clone(), Duration::from_millis(25));
        assert!(short.resolve_node(&token).await.is_none());
        release_tx.send(()).unwrap();
        blocking.await.unwrap().unwrap();
        wait_for_mailbox_drain(&db).await;
        let authority = WsUserAuthority::new(db.clone(), Duration::from_secs(2));
        assert!(authority.resolve_node(&token).await.is_none());
        db.run(|db| {
            db.execute("DROP TABLE users", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(authority.resolve_node(&token).await.is_none());
        db.shutdown().await.unwrap();
        assert!(authority.resolve_node(&token).await.is_none());
    }

    #[tokio::test]
    async fn session_ownership_is_current_and_fails_closed() {
        let db = worker(true);
        db.run(|db| {
            db.execute_batch("CREATE TABLE sessions (id TEXT PRIMARY KEY, user_id TEXT, project_id TEXT, name TEXT, project_path TEXT, created_at TEXT, last_active_at TEXT, viewed_at TEXT, status TEXT, metadata TEXT, shared_with_project INTEGER DEFAULT 0); INSERT INTO sessions VALUES ('s', 'alice', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0);")?;
            Ok(())
        }).await.unwrap();
        let authority = WsUserAuthority::new(db.clone(), Duration::from_secs(2));
        assert!(authority.session_owned("alice", "s").await);
        assert!(!authority.session_owned("bob", "s").await);
        assert!(!authority.session_owned("", "s").await);
        db.run(|db| {
            db.execute("DELETE FROM sessions WHERE id = ?1", ["s"])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(!authority.session_owned("alice", "s").await);
        db.shutdown().await.unwrap();
        assert!(!authority.session_owned("alice", "s").await);
    }

    #[tokio::test]
    async fn database_error_and_zero_deadline_deny() {
        let db = worker(false);
        assert!(
            !WsUserAuthority::new(db.clone(), Duration::from_secs(2))
                .user_exists("alice")
                .await
        );
        assert!(
            !WsUserAuthority::new(db.clone(), Duration::ZERO)
                .user_exists("alice")
                .await
        );
        db.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn overload_and_timeout_deny() {
        let db = worker(true);
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let blocking_db = db.clone();
        let blocking = tokio::spawn(async move {
            blocking_db
                .run(move |_| {
                    let _ = started_tx.send(());
                    release_rx.recv_timeout(Duration::from_secs(5))?;
                    Ok(())
                })
                .await
        });
        started_rx.await.unwrap();
        let authority = WsUserAuthority::new(db.clone(), Duration::from_millis(25));
        // The queued lookup times out while the worker is occupied.
        assert!(!authority.user_exists("alice").await);
        // Its cancelled job still occupies the single slot until dispatched.
        assert!(!authority.user_exists("alice").await);
        release_tx.send(()).unwrap();
        blocking.await.unwrap().unwrap();
        db.shutdown().await.unwrap();
    }
}
