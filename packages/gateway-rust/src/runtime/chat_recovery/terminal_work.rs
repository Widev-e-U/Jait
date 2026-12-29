//! Inspect only terminal calls acknowledged by the interrupted native turn.
use crate::routes::auth::Error;
use crate::runtime::chat_projection::read_terminal_settlement;
use crate::runtime::chat_store::RestartCandidate;
use rusqlite::{Connection, params};
use serde_json::Value;
use std::collections::HashMap;

pub(in crate::runtime) const BLOCKED: &str = "Automatic chat recovery is blocked because a terminal command's outcome could not be verified.";

const MAX_TERMINAL_EVENTS: usize = 256;

fn reference(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 256
            && id.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':')
            })
    })
}

/// A missing result or an observation without a settled outcome blocks this turn.
/// Only return bounded references and status. Output remains behind terminal inspection.
pub(in crate::runtime) fn reconcile(
    db: &Connection,
    candidate: &RestartCandidate,
    request: i64,
    interrupted: i64,
) -> Result<Option<Vec<String>>, Error> {
    let mut statement = db.prepare_cached(
        "SELECT log_id, type, CASE WHEN length(CAST(payload AS BLOB)) <= 1048576 THEN payload END
         FROM session_events WHERE session_id=?1 AND log_id>?2 AND log_id<?3
         AND CASE WHEN json_valid(payload) THEN
             (type='rust.chat.stream' AND json_extract(payload,'$.type')='tool_start'
                AND json_extract(payload,'$.tool') IN ('terminal.run','terminal_run'))
             OR (type='rust.chat.message' AND json_extract(payload,'$.event.type')='tool'
                AND json_extract(payload,'$.event.name') IN ('terminal.run','terminal_run'))
             ELSE 0 END
         ORDER BY log_id LIMIT ?4",
    )?;
    let mut rows = statement.query(params![
        candidate.session_id,
        request,
        interrupted,
        (MAX_TERMINAL_EVENTS + 1) as i64,
    ])?;
    let mut started = HashMap::new();
    let mut settled = Vec::new();
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        let Some(payload) = row.get::<_, Option<String>>(2)? else {
            return Ok(None);
        };
        if count > MAX_TERMINAL_EVENTS {
            return Ok(None);
        }
        let frame: Value = serde_json::from_str(&payload)?;
        if row.get_ref(1)?.as_str()? == "rust.chat.stream" {
            let Some(call_id) = frame["call_id"].as_str().filter(|id| !id.is_empty()) else {
                return Ok(None);
            };
            if started
                .insert(call_id.to_owned(), row.get::<_, i64>(0)?)
                .is_some()
            {
                return Ok(None);
            }
            continue;
        }
        if frame["version"] != 1 {
            return Ok(None);
        }
        let event = &frame["event"];
        let Some(started_at) = event["tool_call_id"]
            .as_str()
            .and_then(|id| started.remove(id))
        else {
            continue;
        };
        let result = &event["result"];
        let data = &result["data"];
        if data["isBackground"] != true {
            // Some terminal tool errors occur after dispatch without a process result.
            if !data["exitCode"].is_number() && data["timedOut"] != true {
                return Ok(None);
            }
            continue;
        }
        let (Some(terminal), Some(execution)) = (
            reference(&data["terminalId"]),
            reference(&data["executionId"]),
        ) else {
            return Ok(None);
        };
        let Some((status, code)) = read_terminal_settlement(
            db,
            &candidate.owner.id,
            &candidate.session_id,
            terminal,
            execution,
            started_at,
        )?
        else {
            return Ok(None);
        };
        match (status.as_str(), code) {
            ("completed" | "failed", Some(code)) if code.is_finite() => {
                settled.push(format!(
                    "Terminal {terminal}, execution {execution}: {status} (exit code {code})."
                ));
            }
            ("timed_out", _) => {
                settled.push(format!(
                    "Terminal {terminal}, execution {execution}: timed out."
                ));
            }
            // Watcher closure supplies no trustworthy process outcome.
            _ => return Ok(None),
        }
    }
    Ok(started.is_empty().then_some(settled))
}
