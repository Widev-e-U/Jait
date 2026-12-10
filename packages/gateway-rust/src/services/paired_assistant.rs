//! Streamed assistant output for an authenticated paired thread turn.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::thread_activity::{
    append_committed_activity, delete_activity, update_assistant_checkpoint,
};

struct Checkpoint {
    activity_id: String,
    content: String,
    checkpoint_at: f64,
    capped: bool,
}

/// Keep the accumulator on the shared database worker so the stream and HTTP
/// acknowledgement use the same state and updates roll back with thread activity.
/// The durable activity is readable through the ordinary thread activity route.
pub(crate) struct PairedAssistant<'a> {
    db: &'a Connection,
    thread_id: &'a str,
    pending: Option<Checkpoint>,
}

impl<'a> PairedAssistant<'a> {
    // Call after checking the current binding inside the write transaction.
    pub(crate) fn load(db: &'a Connection, thread_id: &'a str) -> rusqlite::Result<Self> {
        db.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS paired_assistant (
                thread_id TEXT PRIMARY KEY, owner TEXT NOT NULL, chat TEXT,
                node TEXT NOT NULL, provider_session TEXT NOT NULL, turn_stamp TEXT NOT NULL,
                activity_id TEXT NOT NULL, content TEXT NOT NULL, checkpoint_at REAL NOT NULL,
                capped INTEGER NOT NULL
            ) STRICT",
        )?;
        let pending = db.query_row(
            "SELECT stream.activity_id, stream.content, stream.checkpoint_at, stream.capped
             FROM temp.paired_assistant stream JOIN agent_threads thread ON thread.id = stream.thread_id
             WHERE stream.thread_id = ?1 AND thread.status = 'running' AND stream.owner = thread.user_id
               AND stream.chat IS thread.session_id AND stream.node = thread.execution_node_id
               AND stream.provider_session = thread.provider_session_id AND stream.turn_stamp = thread.updated_at",
            [thread_id],
            |row| Ok(Checkpoint {
                activity_id: row.get(0)?,
                content: row.get(1)?,
                checkpoint_at: row.get(2)?,
                capped: row.get(3)?,
            }),
        ).optional()?;
        Ok(Self {
            db,
            thread_id,
            pending,
        })
    }

    pub(crate) fn push(&mut self, content: &str) -> rusqlite::Result<()> {
        let first = self.pending.is_none();
        let now = self
            .db
            .query_row("SELECT unixepoch('subsec')", [], |row| row.get::<_, f64>(0))?;
        if first {
            self.db.execute(
                "DELETE FROM temp.paired_assistant AS stream WHERE NOT EXISTS (
                    SELECT 1 FROM agent_threads thread WHERE thread.id = stream.thread_id AND thread.status = 'running'
                      AND thread.user_id = stream.owner AND thread.session_id IS stream.chat
                      AND thread.execution_node_id = stream.node AND thread.provider_session_id = stream.provider_session
                      AND thread.updated_at = stream.turn_stamp)",
                [],
            )?;
            // Insert and fill the row in one transaction. Reuse the checkpoint
            // formatter, including the reference's UTF-16 summary boundary.
            let row =
                append_committed_activity(self.db, self.thread_id, "message", "", &Value::Null)?;
            let activity_id = row["id"].as_str().expect("activity ID").to_owned();
            self.db.execute(
                "INSERT INTO temp.paired_assistant
                 SELECT id, user_id, session_id, execution_node_id, provider_session_id, updated_at, ?2, '', ?3, 0
                 FROM agent_threads WHERE id = ?1",
                params![self.thread_id, activity_id, now],
            )?;
            self.pending = Some(Checkpoint {
                activity_id,
                content: String::new(),
                checkpoint_at: now,
                capped: false,
            });
        }
        let checkpoint = self.pending.as_mut().expect("stream initialized");
        if !checkpoint.capped {
            // Use the existing activity payload budget for buffered provider text.
            let room =
                super::thread_activity::MAX_ACTIVITY_PAYLOAD_BYTES - checkpoint.content.len();
            let mut end = content.len().min(room);
            while !content.is_char_boundary(end) {
                end -= 1;
            }
            checkpoint.content.push_str(&content[..end]);
            checkpoint.capped = end != content.len();
        }
        if first || now - checkpoint.checkpoint_at >= 1.0 {
            update_assistant_checkpoint(
                self.db,
                self.thread_id,
                &checkpoint.activity_id,
                &checkpoint.content,
                true,
            )?;
            checkpoint.checkpoint_at = now;
        }
        self.db.execute(
            "UPDATE temp.paired_assistant SET content = ?2, checkpoint_at = ?3, capped = ?4 WHERE thread_id = ?1",
            params![self.thread_id, checkpoint.content, checkpoint.checkpoint_at, checkpoint.capped],
        )?;
        Ok(())
    }

    /// Finalize in place. A matching full assistant message supplies the final
    /// content. Otherwise publish the buffered text before the triggering event.
    /// Returns the original-event activity separately for the regular event mapper.
    pub(crate) fn finish(
        &mut self,
        provider_session: &str,
        full_message: Option<&str>,
        events: &mut Vec<(&'static str, Value)>,
    ) -> rusqlite::Result<Option<Value>> {
        let Some(checkpoint) = self.pending.take() else {
            return Ok(None);
        };
        self.db.execute(
            "DELETE FROM temp.paired_assistant WHERE thread_id = ?1",
            [self.thread_id],
        )?;
        if let Some(content) = full_message.filter(|full| {
            !checkpoint.content.is_empty()
                && !checkpoint.capped
                && full.starts_with(&checkpoint.content)
        }) {
            return update_assistant_checkpoint(
                self.db,
                self.thread_id,
                &checkpoint.activity_id,
                content,
                false,
            );
        }
        if crate::text::js_trim(&checkpoint.content).is_empty() {
            delete_activity(self.db, self.thread_id, &checkpoint.activity_id)?;
        } else if let Some(activity) = update_assistant_checkpoint(
            self.db,
            self.thread_id,
            &checkpoint.activity_id,
            &checkpoint.content,
            false,
        )? {
            events.push(("thread.activity", json!({
                "threadId": self.thread_id, "activity": activity,
                "event": {"type":"message", "sessionId":provider_session, "role":"assistant", "content":checkpoint.content},
            })));
        }
        Ok(None)
    }
}
