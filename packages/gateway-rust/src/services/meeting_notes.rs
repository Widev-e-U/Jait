//! Owner-scoped meeting notes shared by the gateway's readers and editors.
use crate::contracts::bounded_json::Utf16Text;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingNoteMetadata {
    id: String,
    path: String,
    started_at: String,
}

impl MeetingNoteMetadata {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            path: row.get(1)?,
            started_at: row.get(2)?,
        })
    }
}

#[derive(Serialize)]
pub struct MeetingNote {
    #[serde(flatten)]
    metadata: MeetingNoteMetadata,
    markdown: String,
    revision: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingNotePage {
    #[serde(flatten)]
    metadata: MeetingNoteMetadata,
    revision: i64,
    markdown: Utf16Text,
    offset: usize,
    next_offset: Option<usize>,
}

pub struct MeetingNotes<'a> {
    db: &'a Connection,
}

impl<'a> MeetingNotes<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }

    pub fn list(
        &self,
        user: &str,
        limit: i64,
        offset: i64,
        query: &str,
    ) -> rusqlite::Result<Vec<MeetingNoteMetadata>> {
        let mut statement = self.db.prepare(
            "SELECT id, path, started_at FROM meeting_notes WHERE user_id = ?1
             AND (?2 = '' OR instr(lower(path), lower(?2)) > 0 OR instr(lower(markdown), lower(?2)) > 0)
             ORDER BY path DESC, id DESC LIMIT ?3 OFFSET ?4",
        )?;
        let rows = statement.query_map(
            params![user, query, limit, offset],
            MeetingNoteMetadata::from_row,
        )?;
        rows.collect()
    }

    pub fn read(&self, user: &str, id: &str) -> rusqlite::Result<Option<MeetingNote>> {
        self.db.query_row(
            "SELECT id, path, started_at, markdown, revision FROM meeting_notes WHERE user_id = ?1 AND id = ?2",
            params![user, id],
            |row| Ok(MeetingNote {
                metadata: MeetingNoteMetadata::from_row(row)?,
                markdown: row.get(3)?,
                revision: row.get(4)?,
            }),
        ).optional()
    }

    pub fn read_page(
        &self,
        user: &str,
        id: &str,
        offset: usize,
        limit: usize,
    ) -> rusqlite::Result<Option<MeetingNotePage>> {
        let Some(note) = self.read(user, id)? else {
            return Ok(None);
        };
        let mut units = note.markdown.encode_utf16();
        let preceding = offset.checked_sub(1).and_then(|index| units.nth(index));
        let mut units = units.peekable();
        let mut page: Vec<_> = units.by_ref().take(limit).collect();
        let last = page.last().copied().or(preceding);
        if last.is_some_and(|unit| (0xd800..=0xdbff).contains(&unit))
            && let Some(low) = units.next_if(|unit| (0xdc00..=0xdfff).contains(unit))
        {
            page.push(low);
        }
        let next_offset = units.peek().map(|_| offset + page.len());
        Ok(Some(MeetingNotePage {
            metadata: note.metadata,
            markdown: Utf16Text(page),
            revision: note.revision,
            offset,
            next_offset,
        }))
    }

    pub fn update(
        &self,
        user: &str,
        id: &str,
        markdown: &str,
        revision: i32,
    ) -> rusqlite::Result<Option<i64>> {
        self.db
            .query_row(
                "UPDATE meeting_notes SET markdown = ?1, revision = revision + 1
             WHERE user_id = ?2 AND id = ?3 AND revision = ?4 RETURNING revision",
                params![markdown, user, id, revision],
                |row| row.get(0),
            )
            .optional()
    }
}
