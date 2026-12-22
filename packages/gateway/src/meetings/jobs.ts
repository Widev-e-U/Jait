import { MEETING_ATTACHMENTS_MAX_BYTES, MEETING_ATTACHMENTS_MAX_COUNT, MEETING_ATTACHMENT_MAX_BYTES, MEETING_UPLOAD_CHUNK, type MeetingAttachment, type MeetingAttachmentInput, type MeetingJob, type MeetingTranscriptReview } from "@jait/shared";
import type { SqliteDatabase } from "../db/sqlite-shim.js";
import { MeetingEndpoints, type MeetingConfiguration } from "./endpoints.js";

import type { ParticipantVoices } from "./participant-voices.js";
import { guestEnrollmentReady } from "./voice-profile.js";

function attachmentName(name: string): string {
  return name.split(/[\\/]/).pop()?.trim().slice(0, 200) ?? "";
}

function collectsVoices(configuration: MeetingConfiguration): boolean {
  return !!configuration.learnMeetingVoices && guestEnrollmentReady(configuration.voiceProfile);
}

interface Recording {
  id: string;
  user_id: string;
  started_at: string;
  stage: MeetingJob["stage"];
  mime_type: string;
  total_bytes: number;
  uploaded_bytes: number;
  transcript: string | null;
  live_edits: string | null;
  auto_save: number;
  summary: string | null;
  note_path: string | null;
  note_url: string | null;
  error: string | null;
}

export class MeetingJobs {
  private readonly shutdown = new AbortController();
  private active?: Promise<void>;

  constructor(private readonly db: SqliteDatabase, private readonly settings: (userId: string) => MeetingConfiguration,
    private readonly voices: ParticipantVoices, private readonly provider: (userId: string) => import("./provider.js").MeetingCompletion) {}

  private row(userId: string, id?: string): Recording | undefined {
    return (id
      ? this.db.prepare("SELECT * FROM meeting_recordings WHERE user_id = ? AND id = ?").get(userId, id)
      : this.db.prepare("SELECT * FROM meeting_recordings WHERE user_id = ? ORDER BY (stage <> 'complete') DESC, created_at DESC LIMIT 1").get(userId)) as Recording | undefined;
  }

  get(userId: string, id?: string): MeetingJob | null {
    const row = this.row(userId, id);
    return row ? { id: row.id, stage: row.stage, startedAt: row.started_at, uploadedBytes: row.uploaded_bytes,
      transcript: row.stage === "reviewing" ? row.transcript ?? "" : undefined,
      notePath: row.note_path ?? undefined, noteUrl: row.note_url ?? undefined, error: row.error ?? undefined } : null;
  }

  create(userId: string, input: { id: string; startedAt: string; totalBytes: number; mimeType: string }): MeetingJob | null {
    const existing = this.row(userId, input.id);
    if (existing) return existing.total_bytes === input.totalBytes && existing.mime_type === input.mimeType ? this.get(userId, input.id) : null;
    this.db.prepare(`INSERT OR IGNORE INTO meeting_recordings
      (id, user_id, started_at, stage, mime_type, total_bytes, created_at) SELECT ?, ?, ?, 'uploading', ?, ?, ? WHERE NOT EXISTS (SELECT 1 FROM meeting_notes WHERE user_id = ? AND id = ?)`)
      .run(input.id, userId, input.startedAt, input.mimeType, input.totalBytes, new Date().toISOString(), userId, input.id);
    return this.get(userId, input.id);
  }

  append(userId: string, id: string, offset: number, bytes: Buffer): MeetingJob | null {
    const row = this.row(userId, id);
    if (!row) return null;
    // A response lost after a committed append can be retried at the same offset.
    if (offset < row.uploaded_bytes && offset + bytes.length <= row.uploaded_bytes) return this.get(userId, id);
    if (row.stage !== "uploading" || offset !== row.uploaded_bytes || offset >= row.total_bytes
      || bytes.length !== Math.min(MEETING_UPLOAD_CHUNK, row.total_bytes - offset)) return null;
    this.db.transaction(() => {
      this.db.prepare("INSERT INTO meeting_recording_chunks VALUES (?, ?, ?)").run(id, offset, bytes);
      this.db.prepare("UPDATE meeting_recordings SET uploaded_bytes = ? WHERE id = ?").run(offset + bytes.length, id);
    }).immediate();
    return this.get(userId, id);
  }

  submit(userId: string, id: string, retry = false, review?: MeetingTranscriptReview): MeetingJob | null {
    const row = this.row(userId, id);
    if (!row || row.total_bytes !== row.uploaded_bytes) return null;
    if (row.stage === "uploading" && !retry && review?.complete) {
      this.checkpointTranscript(id, review.transcript, review.autoSave ? "summarizing" : "reviewing", collectsVoices(this.settings(userId)));
      this.start();
    } else if (row.stage === (retry ? "failed" : "uploading")) {
      const stage = row.summary ? "saving" : row.transcript !== null ? "summarizing" : "transcribing";
      this.db.prepare("UPDATE meeting_recordings SET stage = ?, live_edits = ?, auto_save = ?, error = NULL WHERE id = ?")
        .run(stage, review?.transcript ?? row.live_edits, review ? Number(review.autoSave === true) : row.auto_save, id);
      this.start();
    }
    return this.get(userId, id);
  }

  save(userId: string, id: string, transcript: string): MeetingJob | null {
    const row = this.row(userId, id);
    if (!row) return null;
    if (row.stage === "reviewing") {
      this.db.prepare("UPDATE meeting_recordings SET transcript = ?, stage = 'summarizing' WHERE id = ?").run(transcript, id);
      this.start();
    } else if (!["summarizing", "saving", "complete"].includes(row.stage)) return null;
    return this.get(userId, id);
  }

  private attachmentRows(userId: string, meetingId: string) {
    return this.db.prepare("SELECT id, name, mime_type, LENGTH(data) AS size FROM meeting_attachments WHERE user_id = ? AND meeting_id = ? ORDER BY rowid")
      .all(userId, meetingId) as { id: string; name: string; mime_type: string; size: number }[];
  }

  listAttachments(userId: string, meetingId: string): MeetingAttachment[] {
    return this.attachmentRows(userId, meetingId).map(row => ({ id: row.id, name: row.name, mimeType: row.mime_type, size: row.size }));
  }

  addAttachments(userId: string, id: string, inputs: MeetingAttachmentInput[]): MeetingAttachment[] | null {
    const row = this.row(userId, id);
    if (!row || row.stage === "complete") return null;
    const existing = this.attachmentRows(userId, id);
    const fresh = inputs.filter(input => !existing.some(current => current.id === input.id));
    if (existing.length + fresh.length > MEETING_ATTACHMENTS_MAX_COUNT) return null;
    const decoded = fresh.map(input => ({ input, name: attachmentName(input.name), bytes: Buffer.from(input.data, "base64") }));
    if (decoded.some(({ name, bytes }) => !name || bytes.length === 0 || bytes.length > MEETING_ATTACHMENT_MAX_BYTES)) return null;
    const total = existing.reduce((sum, current) => sum + current.size, 0) + decoded.reduce((sum, { bytes }) => sum + bytes.length, 0);
    if (total > MEETING_ATTACHMENTS_MAX_BYTES) return null;
    const now = new Date().toISOString();
    this.db.transaction(() => {
      for (const { input, name, bytes } of decoded) {
        this.db.prepare("INSERT OR IGNORE INTO meeting_attachments (user_id, id, meeting_id, name, mime_type, data, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
          .run(userId, input.id, id, name, input.mimeType, bytes, now);
      }
    }).immediate();
    return this.listAttachments(userId, id);
  }

  attachment(userId: string, meetingId: string, attachmentId: string) {
    const row = this.db.prepare("SELECT name, mime_type, data FROM meeting_attachments WHERE user_id = ? AND meeting_id = ? AND id = ?")
      .get(userId, meetingId, attachmentId) as { name: string; mime_type: string; data: Uint8Array } | undefined;
    return row ? { name: row.name, mimeType: row.mime_type, data: Buffer.from(row.data) } : undefined;
  }

  removeAttachment(userId: string, id: string, attachmentId: string): boolean {
    const row = this.row(userId, id);
    if (!row || !["uploading", "reviewing"].includes(row.stage)) return false;
    this.db.prepare("DELETE FROM meeting_attachments WHERE user_id = ? AND meeting_id = ? AND id = ?")
      .run(userId, id, attachmentId);
    return true;
  }

  private checkpointTranscript(id: string, transcript: string, stage: "reviewing" | "summarizing", keepAudio: boolean): void {
    this.db.transaction(() => {
      this.db.prepare("UPDATE meeting_recordings SET transcript = ?, live_edits = NULL, stage = ? WHERE id = ?").run(transcript, stage, id);
      if (!keepAudio) this.deleteAudio(id);
    }).immediate();
  }

  private deleteAudio(id: string): void {
    this.db.prepare("DELETE FROM meeting_recording_chunks WHERE recording_id = ?").run(id);
  }

  private readAudio(id: string): Buffer {
    const chunks = this.db.prepare("SELECT audio FROM meeting_recording_chunks WHERE recording_id = ? ORDER BY byte_offset").all(id) as { audio: Uint8Array }[];
    return Buffer.concat(chunks.map(chunk => chunk.audio));
  }

  discard(userId: string, id: string): boolean {
    const row = this.row(userId, id);
    if (row?.stage !== "uploading" && row?.stage !== "failed" && row?.stage !== "reviewing") return false;
    this.db.transaction(() => {
      this.deleteAudio(id);
      this.db.prepare("DELETE FROM meeting_attachments WHERE meeting_id = ?").run(id);
      this.db.prepare("DELETE FROM meeting_recordings WHERE id = ?").run(id);
    }).immediate();
    return true;
  }

  start(): void {
    if (this.active || this.shutdown.signal.aborted) return;
    const next = this.db.prepare("SELECT * FROM meeting_recordings WHERE stage IN ('transcribing', 'summarizing', 'saving') ORDER BY created_at LIMIT 1").get() as Recording | undefined;
    if (!next) return;
    this.active = this.process(next).finally(() => {
      this.active = undefined;
      this.start();
    });
  }

  async close(): Promise<void> {
    this.shutdown.abort();
    await this.active;
  }

  private async process(row: Recording): Promise<void> {
    let stage = row.stage;
    try {
      const configuration = this.settings(row.user_id);
      const endpoints = new MeetingEndpoints(configuration, this.shutdown.signal, this.provider(row.user_id));
      const collect = collectsVoices(configuration);
      let transcript = row.transcript;
      if (transcript === null) {
        transcript = await endpoints.transcribe(this.readAudio(row.id), row.mime_type, row.live_edits !== null);
        const needsReview = row.live_edits !== null && !row.auto_save;
        if (row.live_edits) transcript = `${transcript}\n\nLive edits and speaker assignments\n${row.live_edits}`.trim();
        this.checkpointTranscript(row.id, transcript, needsReview ? "reviewing" : "summarizing", collect);
        if (needsReview) return;
      }
      stage = "summarizing";
      if (collect) {
        const audio = this.readAudio(row.id);
        if (audio.length) {
          try {
            const candidates = await endpoints.speakerCandidates(audio, row.mime_type);
            const current = this.settings(row.user_id);
            if (!this.shutdown.signal.aborted && collectsVoices(current)
              && current.parakeetUrl === configuration.parakeetUrl
              && current.voiceProfile?.enrollmentId === configuration.voiceProfile?.enrollmentId) {
              this.voices.remember(row.user_id, current.voiceProfile, row.started_at, candidates);
            }
          } catch {
            // Older adapters and unavailable speaker models must not block meeting notes.
          }
        }
      }
      if (this.shutdown.signal.aborted) return;
      this.deleteAudio(row.id);
      const summary = row.summary ?? (transcript ? await endpoints.summarize(transcript) : "## Summary\n\nNo speech was recorded.");
      this.db.prepare("UPDATE meeting_recordings SET summary = ?, stage = 'saving' WHERE id = ?").run(summary, row.id);
      stage = "saving";
      const date = row.started_at.slice(0, 10);
      const path = `Meetings/${date.slice(0, 4)}/${date.slice(5, 7)}/${date} Meeting ${row.id}.md`;
      const screenshots = this.listAttachments(row.user_id, row.id);
      const screenshotsSection = screenshots.length
        ? `\n\n## Screenshots\n\n${screenshots.map(item => `![${item.name.replace(/[\[\]]/g, "")}](attachments/${item.id})`).join("\n\n")}`
        : "";
      const body = `# Meeting ${date}\n\nRecorded at ${row.started_at}\n\n${summary}${screenshotsSection}\n\n## Transcript\n\n${transcript.split("\n").map(line => `    ${line}`).join("\n")}\n`;
      const url = `/memory?meeting=${encodeURIComponent(row.id)}`;
      this.db.transaction(() => {
        const result = this.db.prepare(`UPDATE meeting_recordings SET stage = 'complete', note_path = ?, note_url = ?,
          transcript = NULL, summary = NULL WHERE user_id = ? AND id = ? AND stage = 'saving' RETURNING id`).get(path, url, row.user_id, row.id);
        if (!result) return;
        this.db.prepare("INSERT INTO meeting_notes (user_id, id, path, started_at, markdown) VALUES (?, ?, ?, ?, ?)")
          .run(row.user_id, row.id, path, row.started_at, body);
        this.db.prepare(`DELETE FROM meeting_recordings WHERE user_id = ? AND stage = 'complete' AND id NOT IN
          (SELECT id FROM meeting_recordings WHERE user_id = ? AND stage = 'complete' ORDER BY created_at DESC LIMIT 20)`)
          .run(row.user_id, row.user_id);
      }).immediate();
    } catch {
      if (this.shutdown.signal.aborted) return;
      const message = stage === "transcribing" ? "Parakeet could not transcribe this recording."
        : stage === "summarizing" ? "The meeting chat provider could not summarize this transcript." : "Jait Memory could not save the note.";
      this.db.prepare("UPDATE meeting_recordings SET stage = 'failed', error = ? WHERE id = ?").run(message, row.id);
    }
  }
}
