//! An edit retires a bounded interval for replay. Keep the immutable event
//! sequence, execution evidence and consumed client message IDs for audit.
use rusqlite::{Connection, Error, OptionalExtension, Transaction, params};

const VISIBLE: &str = "(SELECT e.* FROM session_events e WHERE NOT EXISTS (
    SELECT 1 FROM rust_chat_edits cut WHERE cut.session_id=e.session_id
        AND e.log_id BETWEEN cut.first_log AND cut.last_log))";

/// Only these two fixed SQL fragments can enter a reader's FROM clause.
/// Keep the original indexed queries for sessions without edits.
pub(crate) fn source(db: &Connection, session: &str) -> rusqlite::Result<&'static str> {
    if db.table_exists(None, "rust_chat_edits")?
        && db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM rust_chat_edits WHERE session_id=?1)")?
            .query_row([session], |row| row.get::<_, bool>(0))?
    {
        Ok(VISIBLE)
    } else {
        Ok("session_events")
    }
}

/// Called after the active owner and project checks, before deleting any row.
pub(crate) fn record(
    tx: &Transaction<'_>,
    session: &str,
    target: &str,
    content: &str,
) -> rusqlite::Result<()> {
    let through =
        super::chat_history_import::boundary(tx, session).map_err(|_| Error::InvalidQuery)?;
    let last: Option<i64> = tx.query_row(
        "SELECT max(log_id) FROM session_events WHERE session_id=?1 AND log_id>?2
         AND type IN ('rust.chat.message','rust.chat.stream','rust.chat.terminal_receipt')",
        params![session, through],
        |row| row.get(0),
    )?;
    let Some(last) = last else { return Ok(()) };
    let events = source(tx, session)?;
    // Forks and registered imports precede all currently replayable native events.
    let prefix = (tx.table_exists(None, "rust_chat_fork_messages")?
        && tx.query_row("SELECT EXISTS(SELECT 1 FROM rust_chat_fork_messages
            WHERE session_id=?1 AND message_id=?2)", params![session,target], |r| r.get::<_,bool>(0))?)
        || (tx.table_exists(None,"rust_chat_imports")?
        && tx.query_row("SELECT EXISTS(SELECT 1 FROM rust_chat_imports i JOIN sessions s
            ON i.session_id=s.id AND i.owner_id=s.user_id WHERE i.session_id=?1 AND i.message_id=?2)",
            params![session,target], |r| r.get::<_,bool>(0))?);
    let first = if prefix {
        through + 1
    } else {
        let has_clients = tx.table_exists(None, "rust_chat_client_ids")?;
        let client: Option<i64> = if has_clients {
            tx.query_row(
                "SELECT log_id FROM rust_chat_client_ids WHERE session_id=?1 AND client_id=?2",
                params![session, target],
                |r| r.get(0),
            )
            .optional()?
        } else {
            None
        };
        let log = match client {
            Some(log) => log,
            None => {
                let log = target
                    .strip_prefix(&format!("rust-chat:{session}:"))
                    .and_then(|id| id.strip_suffix(":user"))
                    .and_then(|n| n.parse::<i64>().ok())
                    .ok_or(Error::InvalidQuery)?;
                if super::chat_projection::projected_user_id(session, log) != target {
                    return Err(Error::InvalidQuery);
                }
                log
            }
        };
        // Projection prefers a client ID to the generated ID. Require an
        // unambiguous reverse mapping even when the prompt text matches.
        if has_clients
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM rust_chat_client_ids
             WHERE session_id=?1 AND log_id=?2 AND client_id<>?3)",
                params![session, log, target],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::InvalidQuery);
        }
        let valid: bool = tx.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM {events} WHERE session_id=?1 AND log_id=?2
             AND type='rust.chat.message' AND json_extract(payload,'$.version')=1
             AND json_extract(payload,'$.event.type')='user'
             AND json_extract(payload,'$.event.content')=?3)"
            ),
            params![session, log, content],
            |r| r.get(0),
        )?;
        if log <= through || !valid {
            return Err(Error::InvalidQuery);
        }
        log
    };
    if tx.table_exists(None, "rust_chat_turns")?
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE session_id=? AND state='started')",
            [session],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Error::InvalidQuery);
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS rust_chat_edits(
        session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
        first_log INTEGER NOT NULL CHECK(first_log>0),
        last_log INTEGER NOT NULL CHECK(last_log>=first_log),
        PRIMARY KEY(session_id,first_log))",
    )?;
    // A later edit can reach farther back into the retained prefix.
    tx.execute(
        "DELETE FROM rust_chat_edits WHERE session_id=?1 AND first_log>=?2",
        params![session, first],
    )?;
    let written = tx.execute(
        "INSERT INTO rust_chat_edits(session_id,first_log,last_log) VALUES(?1,?2,?3)",
        params![session, first, last],
    )?;
    if written != 1
        || !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM rust_chat_edits
        WHERE session_id=?1 AND first_log=?2 AND last_log=?3)",
            params![session, first, last],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Error::InvalidQuery);
    }
    Ok(())
}
