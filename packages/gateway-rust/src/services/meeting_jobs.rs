//! Durable meeting recording jobs shared by the owner routes and the gateway worker.
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

pub const MAX_BYTES: u32 = 96 * 1024 * 1024;
pub const LIVE_DRAFT_LIMIT: usize = 256_000;
pub const TRANSCRIPT_LIMIT: usize = 2 * 1024 * 1024 + LIVE_DRAFT_LIMIT + 1024;
pub const ATTACHMENT_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const ATTACHMENTS_MAX_COUNT: usize = 10;
pub const ATTACHMENTS_MAX_BYTES: usize = 12 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingAttachment {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub size: usize,
}

pub struct AttachmentInput {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub data: Vec<u8>,
}

fn attachment_name(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(200)
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRecording {
    pub id: String,
    pub started_at: String,
    pub total_bytes: u32,
    pub mime_type: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptReview {
    #[serde(default)]
    pub auto_save: bool,
    pub complete: bool,
    pub transcript: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingJob {
    id: String,
    stage: String,
    started_at: String,
    uploaded_bytes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    transcript: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(super) struct Recording {
    pub id: String,
    pub user_id: String,
    pub stage: String,
    pub started_at: String,
    pub mime_type: String,
    pub total_bytes: u32,
    uploaded_bytes: u32,
    pub transcript: Option<String>,
    pub live_edits: Option<String>,
    pub auto_save: bool,
    pub summary: Option<String>,
    note_path: Option<String>,
    note_url: Option<String>,
    error: Option<String>,
}

impl Recording {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            user_id: row.get("user_id")?,
            stage: row.get("stage")?,
            started_at: row.get("started_at")?,
            mime_type: row.get("mime_type")?,
            total_bytes: row.get("total_bytes")?,
            uploaded_bytes: row.get("uploaded_bytes")?,
            transcript: row.get("transcript")?,
            live_edits: row.get("live_edits")?,
            auto_save: row.get("auto_save")?,
            summary: row.get("summary")?,
            note_path: row.get("note_path")?,
            note_url: row.get("note_url")?,
            error: row.get("error")?,
        })
    }

    fn public(self) -> MeetingJob {
        MeetingJob {
            transcript: (self.stage == "reviewing").then(|| self.transcript.unwrap_or_default()),
            id: self.id,
            stage: self.stage,
            started_at: self.started_at,
            uploaded_bytes: self.uploaded_bytes,
            note_path: self.note_path,
            note_url: self.note_url,
            error: self.error,
        }
    }
}

pub struct MeetingJobStore<'a>(pub &'a Connection);

impl MeetingJobStore<'_> {
    pub(super) fn find(&self, owner: &str, id: &str) -> rusqlite::Result<Option<Recording>> {
        self.0
            .query_row(
                "SELECT * FROM meeting_recordings WHERE user_id = ? AND id = ?",
                params![owner, id],
                Recording::read,
            )
            .optional()
    }

    pub fn latest(&self, owner: &str) -> rusqlite::Result<Option<MeetingJob>> {
        Ok(self
            .0
            .query_row(
                "SELECT * FROM meeting_recordings WHERE user_id = ?
            ORDER BY (stage <> 'complete') DESC, created_at DESC LIMIT 1",
                [owner],
                Recording::read,
            )
            .optional()?
            .map(Recording::public))
    }

    pub fn create(
        &self,
        owner: &str,
        input: CreateRecording,
    ) -> rusqlite::Result<Option<MeetingJob>> {
        self.0.execute(
            "INSERT OR IGNORE INTO meeting_recordings
            (id, user_id, started_at, stage, mime_type, total_bytes, created_at)
            SELECT ?, ?, ?, 'uploading', ?, ?, ? WHERE NOT EXISTS (SELECT 1 FROM meeting_notes WHERE user_id = ? AND id = ?)",
            params![
                input.id,
                owner,
                input.started_at,
                input.mime_type,
                input.total_bytes,
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                owner,
                input.id,
            ],
        )?;
        Ok(self
            .find(owner, &input.id)?
            .filter(|row| row.total_bytes == input.total_bytes && row.mime_type == input.mime_type)
            .map(Recording::public))
    }

    pub fn append(
        &self,
        owner: &str,
        id: &str,
        offset: u32,
        bytes: &[u8],
    ) -> rusqlite::Result<Option<MeetingJob>> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let store = MeetingJobStore(&tx);
        let Some(mut row) = store.find(owner, id)? else {
            return Ok(None);
        };
        let Ok(length) = u32::try_from(bytes.len()) else {
            return Ok(None);
        };
        let Some(end) = offset.checked_add(length) else {
            return Ok(None);
        };
        if offset < row.uploaded_bytes && end <= row.uploaded_bytes {
            return Ok(Some(row.public()));
        }
        if row.stage != "uploading"
            || offset != row.uploaded_bytes
            || offset >= row.total_bytes
            || bytes.len()
                != super::meeting_recordings::UPLOAD_CHUNK.min((row.total_bytes - offset) as usize)
        {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO meeting_recording_chunks VALUES (?, ?, ?)",
            params![id, offset, bytes],
        )?;
        tx.execute(
            "UPDATE meeting_recordings SET uploaded_bytes = ? WHERE user_id = ? AND id = ?",
            params![end, owner, id],
        )?;
        tx.commit()?;
        row.uploaded_bytes = end;
        Ok(Some(row.public()))
    }

    pub fn submit(
        &self,
        owner: &str,
        id: &str,
        retry: bool,
        review: Option<TranscriptReview>,
        keep_audio: bool,
    ) -> rusqlite::Result<Option<MeetingJob>> {
        let Some(row) = self.find(owner, id)? else {
            return Ok(None);
        };
        if row.total_bytes != row.uploaded_bytes {
            return Ok(None);
        }
        if row.stage != if retry { "failed" } else { "uploading" } {
            return Ok(Some(row.public()));
        }
        match review {
            Some(review) if review.complete && !retry => {
                self.checkpoint_transcript(&row, &review.transcript, review.auto_save, keep_audio)?;
            }
            review => {
                let stage = if row.summary.as_ref().is_some_and(|s| !s.is_empty()) {
                    "saving"
                } else if row.transcript.is_some() {
                    "summarizing"
                } else {
                    "transcribing"
                };
                let (edits, auto_save) = review.map_or((row.live_edits, row.auto_save), |review| {
                    (Some(review.transcript), review.auto_save)
                });
                self.0.execute("UPDATE meeting_recordings SET stage = ?, live_edits = ?, auto_save = ?, error = NULL
                    WHERE user_id = ? AND id = ?", params![stage, edits, auto_save, owner, id])?;
            }
        }
        Ok(self.find(owner, id)?.map(Recording::public))
    }

    pub fn save(
        &self,
        owner: &str,
        id: &str,
        transcript: &str,
    ) -> rusqlite::Result<Option<MeetingJob>> {
        let Some(row) = self.find(owner, id)? else {
            return Ok(None);
        };
        match row.stage.as_str() {
            "reviewing" => {
                self.0.execute(
                    "UPDATE meeting_recordings SET transcript = ?, stage = 'summarizing'
                    WHERE user_id = ? AND id = ?",
                    params![transcript, owner, id],
                )?;
                Ok(self.find(owner, id)?.map(Recording::public))
            }
            "summarizing" | "saving" | "complete" => Ok(Some(row.public())),
            _ => Ok(None),
        }
    }

    pub fn attachments_list(
        &self,
        owner: &str,
        meeting_id: &str,
    ) -> rusqlite::Result<Vec<MeetingAttachment>> {
        let mut statement = self.0.prepare(
            "SELECT id, name, mime_type, LENGTH(data) FROM meeting_attachments
            WHERE user_id = ? AND meeting_id = ? ORDER BY rowid",
        )?;
        let rows = statement.query_map(params![owner, meeting_id], |row| {
            let size: i64 = row.get(3)?;
            Ok(MeetingAttachment {
                id: row.get(0)?,
                name: row.get(1)?,
                mime_type: row.get(2)?,
                size: size as usize,
            })
        })?;
        rows.collect()
    }

    pub fn add_attachments(
        &self,
        owner: &str,
        id: &str,
        inputs: Vec<AttachmentInput>,
    ) -> rusqlite::Result<Option<Vec<MeetingAttachment>>> {
        let Some(row) = self.find(owner, id)? else {
            return Ok(None);
        };
        if row.stage == "complete" {
            return Ok(None);
        }
        let existing = self.attachments_list(owner, id)?;
        let fresh: Vec<AttachmentInput> = inputs
            .into_iter()
            .filter(|input| !existing.iter().any(|current| current.id == input.id))
            .collect();
        if existing.len() + fresh.len() > ATTACHMENTS_MAX_COUNT {
            return Ok(None);
        }
        let total: usize = existing.iter().map(|item| item.size).sum::<usize>()
            + fresh.iter().map(|input| input.data.len()).sum::<usize>();
        if total > ATTACHMENTS_MAX_BYTES
            || fresh
                .iter()
                .any(|input| input.data.is_empty() || input.data.len() > ATTACHMENT_MAX_BYTES)
        {
            return Ok(None);
        }
        let mut prepared = Vec::with_capacity(fresh.len());
        for input in fresh {
            let name = attachment_name(&input.name);
            if name.is_empty() {
                return Ok(None);
            }
            prepared.push((input, name));
        }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        for (input, name) in prepared {
            tx.execute(
                "INSERT OR IGNORE INTO meeting_attachments (user_id, id, meeting_id, name, mime_type, data, created_at)
                VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![owner, input.id, id, name, input.mime_type, input.data, now],
            )?;
        }
        tx.commit()?;
        Ok(Some(self.attachments_list(owner, id)?))
    }

    pub fn attachment(
        &self,
        owner: &str,
        meeting_id: &str,
        attachment_id: &str,
    ) -> rusqlite::Result<Option<(String, Vec<u8>)>> {
        self.0
            .query_row(
                "SELECT mime_type, data FROM meeting_attachments
                WHERE user_id = ? AND meeting_id = ? AND id = ?",
                params![owner, meeting_id, attachment_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
    }

    pub fn remove_attachment(
        &self,
        owner: &str,
        id: &str,
        attachment_id: &str,
    ) -> rusqlite::Result<bool> {
        let Some(row) = self.find(owner, id)? else {
            return Ok(false);
        };
        if !matches!(row.stage.as_str(), "uploading" | "reviewing") {
            return Ok(false);
        }
        self.0.execute(
            "DELETE FROM meeting_attachments WHERE user_id = ? AND meeting_id = ? AND id = ?",
            params![owner, id, attachment_id],
        )?;
        Ok(true)
    }

    pub fn discard(&self, owner: &str, id: &str) -> rusqlite::Result<bool> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "DELETE FROM meeting_recordings WHERE user_id = ? AND id = ?
            AND stage IN ('uploading', 'failed', 'reviewing')",
            params![owner, id],
        )?;
        if changed != 0 {
            tx.execute(
                "DELETE FROM meeting_recording_chunks WHERE recording_id = ?",
                [id],
            )?;
            tx.execute("DELETE FROM meeting_attachments WHERE meeting_id = ?", [id])?;
        }
        tx.commit()?;
        Ok(changed != 0)
    }

    pub(super) fn next(&self) -> rusqlite::Result<Option<Recording>> {
        self.0.query_row("SELECT * FROM meeting_recordings WHERE stage IN ('transcribing', 'summarizing', 'saving')
            ORDER BY created_at LIMIT 1", [], Recording::read).optional()
    }

    pub(super) fn audio(&self, owner: &str, id: &str) -> rusqlite::Result<Option<Vec<u8>>> {
        let Some(row) = self.find(owner, id)? else {
            return Ok(None);
        };
        if !(1..=MAX_BYTES).contains(&row.total_bytes) || row.uploaded_bytes != row.total_bytes {
            return Ok(None);
        }
        let mut statement = self.0.prepare(
            "SELECT byte_offset, length(audio), audio FROM meeting_recording_chunks
            WHERE recording_id = ? ORDER BY byte_offset",
        )?;
        let mut chunks = statement.query([&row.id])?;
        let total = row.total_bytes as usize;
        let mut audio = Vec::with_capacity(total);
        while let Some(chunk) = chunks.next()? {
            let offset = chunk.get::<_, u32>(0)? as usize;
            let len = chunk.get::<_, u32>(1)? as usize;
            if offset != audio.len() || len == 0 || len > total - audio.len() {
                return Ok(None);
            }
            audio.extend_from_slice(
                chunk
                    .get_ref(2)?
                    .as_blob()
                    .map_err(|_| rusqlite::Error::InvalidQuery)?,
            );
        }
        Ok((audio.len() == total).then_some(audio))
    }

    pub(super) fn checkpoint_transcript(
        &self,
        row: &Recording,
        transcript: &str,
        auto_save: bool,
        keep_audio: bool,
    ) -> rusqlite::Result<()> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let stage = if auto_save {
            "summarizing"
        } else {
            "reviewing"
        };
        tx.execute(
            "UPDATE meeting_recordings SET transcript = ?, live_edits = NULL, stage = ?
            WHERE user_id = ? AND id = ?",
            params![transcript, stage, row.user_id, row.id],
        )?;
        if !keep_audio {
            MeetingJobStore(&tx).clear_audio(&row.user_id, &row.id)?;
        }
        tx.commit()
    }

    pub(super) fn clear_audio(&self, owner: &str, id: &str) -> rusqlite::Result<()> {
        self.0.execute(
            "DELETE FROM meeting_recording_chunks WHERE recording_id = ? AND EXISTS
            (SELECT 1 FROM meeting_recordings WHERE id = ? AND user_id = ?)",
            params![id, id, owner],
        )?;
        Ok(())
    }

    pub(super) fn checkpoint_summary(
        &self,
        row: &Recording,
        summary: &str,
    ) -> rusqlite::Result<()> {
        self.0.execute(
            "UPDATE meeting_recordings SET summary = ?, stage = 'saving'
            WHERE user_id = ? AND id = ?",
            params![summary, row.user_id, row.id],
        )?;
        Ok(())
    }

    pub(super) fn complete(
        &self,
        row: &Recording,
        path: &str,
        markdown: &str,
    ) -> rusqlite::Result<()> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let url = format!("/memory?meeting={}", row.id);
        let changed = tx.execute("UPDATE meeting_recordings SET stage = 'complete', note_path = ?, note_url = ?, transcript = NULL, summary = NULL
            WHERE user_id = ? AND id = ? AND stage = 'saving'", params![path, url, row.user_id, row.id])?;
        if changed == 0 {
            return Ok(());
        }
        tx.execute("INSERT INTO meeting_notes (user_id, id, path, started_at, markdown) VALUES (?, ?, ?, ?, ?)",
            params![row.user_id, row.id, path, row.started_at, markdown])?;
        tx.execute("DELETE FROM meeting_recordings WHERE user_id = ? AND stage = 'complete' AND id NOT IN
            (SELECT id FROM meeting_recordings WHERE user_id = ? AND stage = 'complete' ORDER BY created_at DESC LIMIT 20)",
            params![row.user_id, row.user_id])?;
        tx.commit()
    }

    pub(super) fn fail(&self, row: &Recording, reason: &str) -> rusqlite::Result<()> {
        self.0.execute(
            "UPDATE meeting_recordings SET stage = 'failed', error = ?
            WHERE user_id = ? AND id = ?",
            params![reason, row.user_id, row.id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE meeting_recordings (
                    id TEXT PRIMARY KEY, user_id TEXT NOT NULL, started_at TEXT NOT NULL,
                    stage TEXT NOT NULL, mime_type TEXT NOT NULL, total_bytes INTEGER NOT NULL,
                    uploaded_bytes INTEGER NOT NULL DEFAULT 0, transcript TEXT, live_edits TEXT,
                    auto_save INTEGER NOT NULL DEFAULT 0, summary TEXT, note_path TEXT,
                    note_url TEXT, error TEXT, created_at TEXT NOT NULL
                );
                CREATE TABLE meeting_recording_chunks (
                    recording_id TEXT NOT NULL, byte_offset INTEGER NOT NULL, audio BLOB NOT NULL
                );
                CREATE TABLE meeting_notes (
                    user_id TEXT NOT NULL, id TEXT NOT NULL, path TEXT NOT NULL,
                    started_at TEXT NOT NULL, markdown TEXT NOT NULL,
                    revision INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (user_id, id)
                );
                CREATE TABLE meeting_attachments (
                    user_id TEXT NOT NULL, id TEXT NOT NULL, meeting_id TEXT NOT NULL,
                    name TEXT NOT NULL, mime_type TEXT NOT NULL, data BLOB NOT NULL,
                    created_at TEXT NOT NULL, PRIMARY KEY (user_id, id)
                );",
            )
            .unwrap();
        connection
    }

    fn insert_row(
        connection: &Connection,
        id: &str,
        stage: &str,
        transcript: Option<&str>,
        summary: Option<&str>,
    ) {
        connection
            .execute(
                "INSERT INTO meeting_recordings
                (id, user_id, started_at, stage, mime_type, total_bytes, uploaded_bytes,
                 transcript, summary, created_at)
                VALUES (?, 'owner', '2025-01-01T00:00:00.000Z', ?, 'audio/webm', 4, 4, ?, ?, ?)",
                params![
                    id,
                    stage,
                    transcript,
                    summary,
                    format!("2025-01-01T00:00:0{id}.000Z")
                ],
            )
            .unwrap();
    }

    #[test]
    fn interrupted_stages_resume_after_restart() {
        let connection = database();
        insert_row(&connection, "1", "transcribing", None, None);
        connection
            .execute(
                "INSERT INTO meeting_recording_chunks VALUES ('1', 0, X'01020304')",
                [],
            )
            .unwrap();
        let store = MeetingJobStore(&connection);
        let row = store.next().unwrap().expect("transcribing job resumes");
        assert_eq!(row.id, "1");
        assert_eq!(row.stage, "transcribing");
        assert_eq!(
            store.audio(&row.user_id, &row.id).unwrap(),
            Some(vec![1, 2, 3, 4])
        );
        store
            .checkpoint_transcript(&row, "hello", true, false)
            .unwrap();
        let row = store.next().unwrap().expect("summarizing job resumes");
        assert_eq!(row.stage, "summarizing");
        assert_eq!(row.transcript.as_deref(), Some("hello"));
        assert!(store.audio(&row.user_id, &row.id).unwrap().is_none());
        store.checkpoint_summary(&row, "summary").unwrap();
        let row = store.next().unwrap().expect("saving job resumes");
        assert_eq!(row.stage, "saving");
        store.complete(&row, "meetings/1.md", "# Note").unwrap();
        assert!(store.next().unwrap().is_none());
        let note: String = connection
            .query_row(
                "SELECT markdown FROM meeting_notes WHERE user_id = 'owner' AND id = '1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(note, "# Note");
    }

    #[test]
    fn new_job_waits_behind_interrupted_saving_job() {
        let connection = database();
        insert_row(&connection, "1", "saving", Some("done"), Some("summary"));
        insert_row(&connection, "2", "transcribing", None, None);
        let store = MeetingJobStore(&connection);
        let row = store.next().unwrap().unwrap();
        assert_eq!(row.id, "1");
        store.complete(&row, "meetings/1.md", "# First").unwrap();
        let row = store.next().unwrap().unwrap();
        assert_eq!(row.id, "2");
    }

    #[test]
    fn removing_an_attachment_can_be_retried() {
        let connection = database();
        insert_row(&connection, "1", "reviewing", Some("hello"), None);
        let store = MeetingJobStore(&connection);
        store
            .add_attachments(
                "owner",
                "1",
                vec![AttachmentInput {
                    id: "shot".into(),
                    name: "shot.png".into(),
                    mime_type: "image/png".into(),
                    data: vec![1, 2, 3],
                }],
            )
            .unwrap()
            .unwrap();
        assert!(!store.remove_attachment("guest", "1", "shot").unwrap());
        assert!(store.attachment("owner", "1", "shot").unwrap().is_some());
        assert!(store.remove_attachment("owner", "1", "shot").unwrap());
        assert!(store.attachment("owner", "1", "shot").unwrap().is_none());
        assert!(store.remove_attachment("owner", "1", "shot").unwrap());
    }
}
