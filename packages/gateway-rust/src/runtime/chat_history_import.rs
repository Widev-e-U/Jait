//! Offline registration of Node messages. The transcript stays in place. Only
//! exact session, owner and message triples from a stopped database can seed a
//! model turn. A later unregistered row still fails the normal admission check.
use super::{
    application::ApplicationError as Error,
    chat_projection::has_foreign_history,
    chat_recovery::excerpt,
    chat_turn::{TurnEvent, TurnHistory},
};
use crate::text::js_trim;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;
mod tools;

const TABLE: &str = "CREATE TABLE IF NOT EXISTS rust_chat_imports(
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    PRIMARY KEY(session_id,message_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS rust_chat_import_message ON rust_chat_imports(message_id)";

fn has_table(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
        [name],
        |r| r.get(0),
    )
}

pub(super) fn installed(db: &Connection) -> rusqlite::Result<bool> {
    has_table(db, "rust_chat_imports")
}

// A stopped Rust gateway can hand its visible transcript to TypeScript. Never
// use another owner's boundary or silently replay a partially pruned native log.
pub(super) fn boundary(db: &Connection, session: &str) -> Result<i64, Error> {
    if !has_table(db, "rust_chat_handoff")? {
        return Ok(0);
    }
    let row = db
        .query_row(
            "SELECT h.through_log,h.owner_id=s.user_id,EXISTS(SELECT 1 FROM session_events e
         WHERE e.session_id=h.session_id AND e.log_id=h.through_log AND e.type GLOB 'rust.chat.*')
         FROM rust_chat_handoff h JOIN sessions s ON s.id=h.session_id WHERE h.session_id=?1",
            [session],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            },
        )
        .optional()?;
    match row {
        None => Ok(0),
        Some((log, true, true)) if log > 0 => Ok(log),
        _ => Err("Invalid gateway handoff boundary".into()),
    }
}

pub(super) fn run(db: &mut Connection, apply: bool) -> Result<Value, Error> {
    let tx = db.transaction_with_behavior(if apply {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    })?;
    // Check the Node contract even for a database with no eligible sessions.
    tx.prepare("SELECT id,session_id,role,content,created_at,thinking,tool_calls,context_flow,segments FROM messages LIMIT 0")?;
    tx.prepare("SELECT session_id,log_id,type FROM session_events LIMIT 0")?;
    let mut existing = String::from(
        "SELECT EXISTS(SELECT 1 FROM session_events WHERE session_id=?1 AND type GLOB 'rust.chat.*')",
    );
    for table in [
        "rust_chat_fork_messages",
        "rust_chat_client_ids",
        "rust_chat_briefings",
    ] {
        if has_table(&tx, table)? {
            existing.push_str(&format!(
                " OR EXISTS(SELECT 1 FROM {table} WHERE session_id=?1)"
            ));
        }
    }
    let registered = installed(&tx)?;
    if apply {
        tx.execute_batch(TABLE)?;
    }
    let mut sessions = 0u64;
    let mut messages = 0i64;
    let mut native = 0u64;
    let mut conflicts = 0u64;
    let mut unowned = 0u64;
    {
        let mut query = tx.prepare(
            "SELECT s.id,u.id FROM sessions s LEFT JOIN users u ON u.id=s.user_id
             WHERE EXISTS(SELECT 1 FROM messages m WHERE m.session_id=s.id)",
        )?;
        let mut rows = query.query([])?;
        let mut marked = tx.prepare(&existing)?;
        let mut counts=tx.prepare("SELECT count(*),sum(CASE WHEN id IS NULL OR id='' OR instr(id,char(0))>0 OR
            substr(id,1,length(?2))=?2 OR role NOT IN ('user','assistant','system') THEN 1 ELSE 0 END)
            FROM messages WHERE session_id=?1")?;
        while let Some(row) = rows.next()? {
            let session: String = row.get(0)?;
            let Some(owner) = row.get::<_, Option<String>>(1)?.filter(|s| !s.is_empty()) else {
                unowned += 1;
                continue;
            };
            let through = boundary(&tx, &session)?;
            let native_history = if through > 0 {
                tx.query_row("SELECT EXISTS(SELECT 1 FROM session_events WHERE session_id=?1 AND log_id>?2 AND type GLOB 'rust.chat.*')", params![session,through], |r| r.get::<_,bool>(0))?
            } else {
                marked.query_row([&session], |r| r.get::<_, bool>(0))?
            };
            if native_history {
                if has_foreign_history(&tx, &session)? {
                    conflicts += 1;
                } else {
                    native += 1;
                }
                continue;
            }
            // Offline refresh is safe only while the whole transcript is still
            // Node-authored. Native events above require ordered replay instead.
            let previous: i64 = if registered {
                let (total, owned): (i64, i64) = tx.query_row(
                    "SELECT count(*), count(CASE WHEN owner_id=?2 THEN 1 END)
                     FROM rust_chat_imports WHERE session_id=?1",
                    params![session, owner],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                if total != owned {
                    conflicts += 1;
                    continue;
                }
                if total > 0 && !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages m WHERE m.session_id=?1 AND NOT EXISTS(
                     SELECT 1 FROM rust_chat_imports i WHERE i.session_id=?1 AND i.message_id=m.id AND i.owner_id=?2))",
                    params![session,owner], |r| r.get::<_,bool>(0),
                )? {
                    native += 1;
                    continue;
                }
                total
            } else {
                0
            };
            let (n, invalid): (i64, i64) = counts
                .query_row(params![session, format!("rust-chat:{session}:")], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            let invalid = if through > 0 && registered {
                // Reserved native IDs are legal only in the sealed prefix.
                tx.query_row("SELECT count(*) FROM messages m WHERE m.session_id=?1 AND
                    (id IS NULL OR id='' OR instr(id,char(0))>0 OR role NOT IN ('user','assistant','system') OR
                    (substr(id,1,length(?2))=?2 AND NOT EXISTS(SELECT 1 FROM rust_chat_imports i
                     WHERE i.session_id=?1 AND i.message_id=m.id AND i.owner_id=?3)))",
                    params![session,format!("rust-chat:{session}:"),owner], |r| r.get(0))?
            } else {
                invalid
            };
            if invalid != 0 || session.is_empty() || session.contains('\0') {
                conflicts += 1;
                continue;
            }
            // Validate timestamp and bounded history decoding before registering
            // any rows. No tool or provider is invoked during this operation.
            stamp(&tx, &session, false)?;
            read_history(
                &tx,
                &owner,
                &session,
                false,
                &mut TurnHistory::new(Vec::new()),
            )?;
            if apply {
                let inserted = tx.execute(
                    "INSERT INTO rust_chat_imports(session_id,owner_id,message_id)
                    SELECT session_id,?2,id FROM messages WHERE session_id=?1
                    AND id NOT IN (SELECT message_id FROM rust_chat_imports WHERE session_id=?1)",
                    params![session, owner],
                )?;
                if i64::try_from(inserted)? != n - previous || has_foreign_history(&tx, &session)? {
                    return Err("Chat transcript changed during import".into());
                }
            }
            sessions += 1;
            messages = messages
                .checked_add(n - previous)
                .ok_or("Import count overflow")?;
        }
    }
    if apply && conflicts > 0 {
        return Err(format!(
            "{conflicts} mixed or invalid chat histories. No changes were committed."
        )
        .into());
    }
    tx.commit()?;
    Ok(
        json!({"event":"gateway.node-history","applied":apply,"sessions":sessions,"messages":messages,
        "alreadyNative":native,"conflicts":conflicts,"unowned":unowned}),
    )
}

pub(super) fn last_stamp(db: &Connection, session: &str) -> Result<Option<i64>, Error> {
    if installed(db)? {
        stamp(db, session, true)
    } else {
        Ok(None)
    }
}

fn stamp(db: &Connection, session: &str, registered: bool) -> Result<Option<i64>, Error> {
    let query = if registered {
        "SELECT max(m.created_at) FROM rust_chat_imports i JOIN messages m
         ON m.id=i.message_id AND m.session_id=i.session_id WHERE i.session_id=?"
    } else {
        "SELECT max(created_at) FROM messages WHERE session_id=?"
    };
    let value: Option<String> = db.query_row(query, [session], |r| r.get(0))?;
    value
        .map(|s| Ok(chrono::DateTime::parse_from_rfc3339(&s)?.timestamp_millis()))
        .transpose()
}

pub(super) struct Checkpoint {
    pub(super) first: String,
    stamp: String,
    pub(super) summary: String,
    pub(super) summarized_prompts: u64,
}

pub(super) const MAX_SUMMARIZED_PROMPTS: u64 = 9_007_199_254_740_991;

pub(super) fn valid_summary(text: &str) -> bool {
    text.starts_with("[conversation-summary]\n")
        && text.ends_with("\n[/conversation-summary]")
        && text.encode_utf16().count() <= 256_000
}

fn safe_summarized_prompts(value: &Value) -> Option<u64> {
    let number = value.get("summarizedPrompts")?;
    if let Some(count) = number.as_u64() {
        return (count <= MAX_SUMMARIZED_PROMPTS).then_some(count);
    }
    let count = number.as_f64()?;
    (count.is_finite()
        && count.fract() == 0.0
        && count >= 0.0
        && count <= MAX_SUMMARIZED_PROMPTS as f64)
        .then_some(count as u64)
}

pub(super) fn checkpoint(
    db: &Connection,
    owner: &str,
    session: &str,
    registered: bool,
) -> Result<Option<Checkpoint>, Error> {
    if !has_table(db, "chat_history_checkpoints")? {
        return Ok(None);
    }
    // The source prompt and boundary must still be user messages of this
    // session, in order, and (after conversion) both part of this import.
    let mut sql = String::from(
        "SELECT m.id,m.created_at,c.summary FROM chat_history_checkpoints c
        JOIN messages m ON m.session_id=c.session_id AND m.id=c.first_retained_id AND m.role='user'
        JOIN messages p ON p.session_id=c.session_id AND p.id=c.source_prompt_id AND p.role='user'
        WHERE c.session_id=?1 AND c.user_id=?2 AND (m.created_at,m.id)<=(p.created_at,p.id)",
    );
    if registered {
        sql.push_str(" AND m.id IN (SELECT message_id FROM rust_chat_imports WHERE session_id=?1 AND owner_id=?2)
            AND p.id IN (SELECT message_id FROM rust_chat_imports WHERE session_id=?1 AND owner_id=?2)");
    }
    let Some(mut item) = db
        .prepare_cached(&sql)?
        .query_row(params![session, owner], |r| {
            Ok(Checkpoint {
                first: r.get(0)?,
                stamp: r.get(1)?,
                summary: r.get(2)?,
                summarized_prompts: 0,
            })
        })
        .optional()?
    else {
        return Ok(None);
    };
    if let Ok(value) = serde_json::from_str::<Value>(&item.summary) {
        let Some(count) = safe_summarized_prompts(&value) else {
            return Ok(None);
        };
        item.summarized_prompts = count;
        item.summary = value["summary"].as_str().unwrap_or_default().into();
    }
    Ok(valid_summary(&item.summary).then_some(item))
}

pub(super) fn load(
    db: &Connection,
    owner: &str,
    session: &str,
    history: &mut TurnHistory<TurnEvent>,
) -> Result<(), Error> {
    if installed(db)?
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM rust_chat_imports WHERE session_id=?1 AND owner_id=?2)",
            params![session, owner],
            |r| r.get::<_, bool>(0),
        )?
    {
        read_history(db, owner, session, true, history)?;
    }
    Ok(())
}

// Preserve complete rows in the UI. Model input is a bounded tail, with an
// explicit marker if it cannot include everything following the checkpoint.
fn read_history(
    db: &Connection,
    owner: &str,
    session: &str,
    registered: bool,
    history: &mut TurnHistory<TurnEvent>,
) -> Result<(), Error> {
    let anchor = checkpoint(db, owner, session, registered)?;
    let mut sql = String::from(
        "SELECT m.id,m.role,substr(m.content,1,65537),substr(m.thinking,1,16385),
        CASE WHEN length(CAST(m.tool_calls AS BLOB))<=1048576 THEN m.tool_calls END,
        CASE WHEN length(CAST(m.context_flow AS BLOB))>1048576 THEN 0
             WHEN json_valid(m.context_flow) AND m.context_flow IS NOT NULL THEN
               CASE WHEN json_type(m.context_flow,'$.rounds')='array'
               THEN coalesce(json_extract(m.context_flow,'$.provider')='jait',0) ELSE 1 END
             ELSE 1 END,
        CASE WHEN m.role='assistant' AND typeof(m.segments)='text'
             AND length(CAST(m.segments AS BLOB))<=1048576 THEN m.segments END,
        CASE WHEN m.role='assistant' AND length(CAST(m.segments AS BLOB))>1048576
             THEN 1 ELSE 0 END
        FROM messages m WHERE m.session_id=?1 AND m.role IN ('user','assistant')
        AND (?2 IS NULL OR (m.created_at,m.id)>=(?2,?3))",
    );
    if registered {
        sql.push_str(" AND m.id IN (SELECT message_id FROM rust_chat_imports WHERE session_id=?1 AND owner_id=?4)");
    } else {
        sql.push_str(" AND EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?4)");
    }
    sql.push_str(" ORDER BY m.created_at DESC,m.id DESC LIMIT 129");
    let mut query = db.prepare(&sql)?;
    let mut rows = query.query(params![
        session,
        anchor.as_ref().map(|c| &c.stamp),
        anchor.as_ref().map(|c| &c.first),
        owner
    ])?;
    let mut groups = Vec::new();
    let mut tools = tools::Replay::default();
    let mut truncated = false;
    let mut remaining = 320 * 1024usize;
    while let Some(row) = rows.next()? {
        if groups.len() >= 128 {
            truncated = true;
            break;
        }
        let mut group = Vec::new();
        let text: String = row.get(2)?;
        let content = excerpt(&text, 65536);
        truncated |= content.len() != text.len();
        let user = row.get::<_, String>(1)? == "user";
        let prompt_id = if user {
            Some(row.get::<_, String>(0)?)
        } else {
            None
        };
        if user {
            group.push(TurnEvent::User {
                content: content.into(),
            });
        } else {
            if row.get::<_, bool>(5)?
                && let Some(raw) = row.get::<_, Option<String>>(4)?
            {
                tools.append(&raw, session, &row.get::<_, String>(0)?, &mut group);
            }
            let thinking = row.get::<_, Option<String>>(3)?.unwrap_or_default();
            group.push(TurnEvent::Assistant {
                content: content.into(),
                thinking: excerpt(&thinking, 16384).into(),
                tool_calls: vec![],
            });
            truncated |= row.get::<_, bool>(7)?;
            // Node stores delivered human steering in the assistant's transcript row.
            // Reconstruct user text in the same order as fresh provider recovery.
            if let Some(raw) = row.get::<_, Option<String>>(6)?
                && let Ok(Value::Array(segments)) = serde_json::from_str(&raw)
            {
                for segment in segments {
                    if segment["type"] != "steering" || segment["hidden"] == true {
                        continue;
                    }
                    let correction = ["displayContent", "content"]
                        .into_iter()
                        .filter_map(|field| segment[field].as_str())
                        .map(js_trim)
                        .find(|text| !text.is_empty());
                    if let Some(correction) = correction {
                        let content = excerpt(correction, 65536);
                        truncated |= content.len() != correction.len();
                        group.push(TurnEvent::Steering {
                            content: json!(content),
                            receipt: json!({"type":"steering","message":content}),
                        });
                    }
                }
            }
        }
        let encoded =
            serde_json::to_vec(&group.iter().map(TurnEvent::to_message).collect::<Vec<_>>())?.len();
        if encoded > remaining {
            truncated = true;
            break;
        }
        remaining -= encoded;
        groups.push((prompt_id, group));
    }
    if let Some(anchor) = anchor {
        history.summarized_imported_prompts = anchor.summarized_prompts;
        history.messages.push(TurnEvent::HistoryCheckpoint {
            content: anchor.summary,
        });
    }
    if truncated {
        history.messages.push(TurnEvent::HistoryCheckpoint{content:"Earlier messages or long entries were shortened for model context. The original conversation remains in chat history.".into()});
    }
    for (prompt_id, group) in groups.into_iter().rev() {
        if let Some(id) = prompt_id {
            history.prompts.push((history.messages.len(), id));
        }
        history.messages.extend(group);
    }
    Ok(())
}
