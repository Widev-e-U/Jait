//! Transfer only a server-recorded request. Session state alone is client writable.
use super::{Connection, Error, Value, params};
use crate::runtime::{chat_store, execution_sessions::MAX_RESTART_ATTEMPTS};

pub(super) fn transfer(db: &Connection) -> Result<(), Error> {
    chat_store::ensure_lifecycle_schema(db)?;
    let mut query = db.prepare(
        "SELECT s.id,s.user_id,a.value,e.log_id,e.payload,
         (SELECT CASE WHEN x.type='chat.shutdown' THEN x.payload ELSE '{}' END
          FROM session_events x WHERE x.session_id=s.id AND x.log_id>e.log_id
          AND x.type IN ('done','error','chat.shutdown') ORDER BY x.log_id DESC LIMIT 1)
         FROM session_state a JOIN sessions s ON s.id=a.session_id
         JOIN session_events e ON e.session_id=s.id AND e.log_id=(
            SELECT max(log_id) FROM session_events WHERE session_id=s.id
            AND (type='request' OR type GLOB 'rust.chat.*'))
         WHERE a.key='chat.activeTurn' AND s.status='active' AND e.type='request'
         AND length(CAST(a.value AS BLOB)) BETWEEN 1 AND 16384
         AND length(CAST(e.payload AS BLOB)) <= 4000000
         AND EXISTS (SELECT 1 FROM rust_chat_imports i JOIN messages m ON m.id=i.message_id
           WHERE i.session_id=s.id AND i.owner_id=s.user_id AND m.session_id=s.id AND m.role='user')
         AND NOT EXISTS (SELECT 1 FROM rust_chat_recovery WHERE session_id=s.id)
         AND NOT EXISTS (SELECT 1 FROM rust_chat_turns WHERE session_id=s.id AND state='started')",
    )?;
    let mut rows = query.query([])?;
    let mut transfers = Vec::new();
    while let Some(row) = rows.next()? {
        let session: String = row.get(0)?;
        let owner: String = row.get(1)?;
        let raw: String = row.get(2)?;
        let log: i64 = row.get(3)?;
        let (Ok(marker), Ok(request)) = (
            serde_json::from_str::<Value>(&raw),
            serde_json::from_str::<Value>(&row.get::<_, String>(4)?),
        ) else {
            continue;
        };
        let Some(turn) = request["turnId"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 128)
        else {
            continue;
        };
        if marker["turnId"] != turn
            || request["authorUserId"] != owner
            || request["type"] != "request"
            || !request["persona"].is_null()
            || !marker["personaAgentId"].is_null()
            || !request["autoProviderLabel"].is_null()
            || !request["systemNotice"].is_null()
            || request["mode"].as_str().is_none()
            || request["mode"] != marker["mode"]
            || request["provider"] != marker["provider"]
            || request["model"] != marker["model"]
        {
            continue;
        }
        if let Some(end) = row.get::<_, Option<String>>(5)? {
            let Ok(end) = serde_json::from_str::<Value>(&end) else {
                continue;
            };
            if end["type"] != "chat.shutdown" || end["turnId"] != turn {
                continue;
            }
        }
        let attempts = marker
            .get("recoveryAttempts")
            .map_or(0, |v| v.as_i64().unwrap_or(-1));
        if !(0..MAX_RESTART_ATTEMPTS).contains(&attempts) {
            continue;
        }
        let Some(selection) = crate::routes::chat::imported_selection(&request, &marker) else {
            continue;
        };
        transfers.push((
            session,
            owner,
            log,
            format!("node:{turn}"),
            selection,
            attempts,
        ));
    }
    drop(rows);
    for (session, owner, log, turn, selection, attempts) in transfers {
        if db.execute(
            "INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id)
            VALUES(?,?,?,'interrupted',?) ON CONFLICT(turn_id) DO NOTHING",
            params![turn, session, owner, log],
        )? == 0
        {
            continue;
        }
        db.execute(
            "INSERT INTO rust_chat_recovery(session_id,turn_id,selection,attempts) VALUES(?,?,?,?)",
            params![session, turn, selection, attempts],
        )?;
        db.execute(
            "DELETE FROM session_state WHERE session_id=? AND key='chat.activeTurn'",
            [session],
        )?;
    }
    Ok(())
}
