import { z } from "zod";
import type { SqliteDatabase } from "../db/sqlite-shim.js";

export const meetingNoteId = z.string().uuid();
export const meetingNoteEdit = z.object({
  markdown: z.string(),
  revision: z.number().int().min(1).max(2_147_483_646),
});

const metadata = "id, path, started_at AS startedAt";

export class MeetingNotes {
  constructor(private readonly db: SqliteDatabase) {}

  list(userId: string, limit = -1, offset = 0, query = "") {
    return this.db.prepare(`SELECT ${metadata} FROM meeting_notes WHERE user_id = ?
      AND (? = '' OR instr(lower(path), lower(?)) > 0 OR instr(lower(markdown), lower(?)) > 0)
      ORDER BY path DESC, id DESC LIMIT ? OFFSET ?`).all(userId, query, query, query, limit, offset);
  }

  read(userId: string, id: string) {
    return this.db.prepare(`SELECT ${metadata}, markdown, revision FROM meeting_notes WHERE user_id = ? AND id = ?`)
      .get(userId, id) as { id: string; path: string; startedAt: string; markdown: string; revision: number } | undefined;
  }

  readPage(userId: string, id: string, offset: number, limit: number) {
    const note = this.read(userId, id);
    if (!note) return undefined;
    const { markdown, ...fields } = note;
    let end = offset + limit;
    // Keep an emoji or other surrogate pair intact at the page boundary.
    if ((markdown.codePointAt(end - 1) ?? 0) > 0xffff) end++;
    return { ...fields, markdown: markdown.slice(offset, end), offset, nextOffset: end < markdown.length ? end : null };
  }

  update(userId: string, id: string, { markdown, revision }: z.infer<typeof meetingNoteEdit>) {
    return this.db.prepare(`UPDATE meeting_notes SET markdown = ?, revision = revision + 1
      WHERE user_id = ? AND id = ? AND revision = ? RETURNING revision`).get(markdown, userId, id, revision);
  }
}
