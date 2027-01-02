//! Pending delivery of an owned terminal receipt. The output row bounds retention.
//! A NULL attempt count belongs to live dispatch until the next process takes over.
use crate::runtime::execution_sessions::MAX_RESTART_ATTEMPTS;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

pub(crate) struct Pending {
    pub owner: String,
    pub session: String,
    pub log_id: i64,
}

pub(crate) struct Outcome {
    pub terminal: String,
    pub execution: String,
    pub status: String,
    pub code: Option<f64>,
}

pub(in crate::runtime) fn enqueue(
    tx: &Transaction<'_>,
    owner: &str,
    session: &str,
    log_id: i64,
) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS rust_chat_terminal_followups (
            session_id TEXT NOT NULL, owner_id TEXT NOT NULL, log_id INTEGER NOT NULL,
            attempts INTEGER, PRIMARY KEY (session_id, log_id),
            FOREIGN KEY (session_id,log_id) REFERENCES rust_chat_terminal_outputs(session_id,log_id) ON DELETE CASCADE
        )",
    )?;
    tx.execute(
        "INSERT INTO rust_chat_terminal_followups(session_id,owner_id,log_id) VALUES(?,?,?)",
        params![session, owner, log_id],
    )?;
    Ok(())
}

pub(super) fn prepare(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    if tx.table_exists(None, "rust_chat_terminal_followups")? {
        // An interrupted turn owns reconciliation of work inside its own span.
        // Never bypass its missing-result checks or retry limit with a second turn.
        tx.execute(
            "DELETE FROM rust_chat_terminal_followups AS f
             WHERE EXISTS(SELECT 1 FROM rust_chat_recovery r JOIN rust_chat_turns t ON t.turn_id=r.turn_id
                WHERE r.session_id=f.session_id AND t.owner_id=f.owner_id AND t.request_log_id<f.log_id)
             OR NOT EXISTS(SELECT 1 FROM sessions s WHERE s.id=f.session_id AND s.user_id=f.owner_id AND s.status='active')",
            [],
        )?;
        tx.execute(
            "UPDATE rust_chat_terminal_followups SET attempts=0 WHERE attempts IS NULL",
            [],
        )?;
    }
    Ok(())
}

/// Scan at most one result per session each pass. Do not copy command text or output.
pub(crate) fn list(db: &Connection, after: Option<&str>) -> rusqlite::Result<Vec<Pending>> {
    if !db.table_exists(None, "rust_chat_terminal_followups")? {
        return Ok(Vec::new());
    }
    db.prepare_cached(
        "SELECT f.owner_id, f.session_id, min(f.log_id) FROM rust_chat_terminal_followups f
         CROSS JOIN sessions s ON s.id=f.session_id AND s.user_id=f.owner_id
         WHERE f.session_id>?1 AND f.attempts<?2 AND s.status='active'
         AND NOT EXISTS(SELECT 1 FROM rust_chat_recovery r WHERE r.session_id=f.session_id)
         GROUP BY f.session_id ORDER BY f.session_id LIMIT 32",
    )?
    .query_map(
        params![after.unwrap_or_default(), MAX_RESTART_ATTEMPTS],
        |row| {
            Ok(Pending {
                owner: row.get(0)?,
                session: row.get(1)?,
                log_id: row.get(2)?,
            })
        },
    )?
    .collect()
}

/// Recheck after acquiring the session lease. A stopped or superseded delivery
/// cannot be resurrected by a stale scan. Only restart attempts spend the budget.
pub(crate) fn claim(
    db: &Connection,
    pending: &Pending,
    restarting: bool,
) -> rusqlite::Result<Option<Outcome>> {
    let tx = db.unchecked_transaction()?;
    let args = params![pending.session, pending.owner, pending.log_id];
    let outcome = tx
        .query_row(
            "SELECT o.terminal_id, o.execution_id, o.status, o.exit_code
         FROM rust_chat_terminal_followups f JOIN rust_chat_terminal_outputs o
          ON o.session_id=f.session_id AND o.log_id=f.log_id AND o.owner_id=f.owner_id
         JOIN sessions s ON s.id=f.session_id AND s.user_id=f.owner_id
         WHERE f.session_id=?1 AND f.owner_id=?2 AND f.log_id=?3 AND s.status='active'
           AND o.status IN ('completed','failed','timed_out')
           AND NOT EXISTS(SELECT 1 FROM rust_chat_recovery r WHERE r.session_id=f.session_id)",
            args,
            |row| {
                Ok(Outcome {
                    terminal: row.get(0)?,
                    execution: row.get(1)?,
                    status: row.get(2)?,
                    code: row.get(3)?,
                })
            },
        )
        .optional()?;
    if outcome.is_some()
        && restarting
        && tx.execute(
            "UPDATE rust_chat_terminal_followups SET attempts=attempts+1
         WHERE session_id=?1 AND owner_id=?2 AND log_id=?3 AND attempts<?4",
            params![
                pending.session,
                pending.owner,
                pending.log_id,
                MAX_RESTART_ATTEMPTS
            ],
        )? != 1
    {
        return Ok(None);
    }
    tx.commit()?;
    Ok(outcome)
}

pub(crate) fn consume(
    db: &Connection,
    owner: &str,
    session: &str,
    log_id: i64,
) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "DELETE FROM rust_chat_terminal_followups WHERE session_id=? AND owner_id=? AND log_id=?",
        params![session, owner, log_id],
    )? == 1)
}

pub(super) fn discard(db: &Connection, owner: &str, session: &str) -> rusqlite::Result<()> {
    if db.table_exists(None, "rust_chat_terminal_followups")? {
        db.execute(
            "DELETE FROM rust_chat_terminal_followups WHERE session_id=? AND owner_id=?",
            params![session, owner],
        )?;
    }
    Ok(())
}
