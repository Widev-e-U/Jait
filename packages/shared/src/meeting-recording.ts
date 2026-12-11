export const MEETING_NOTE_BODY_LIMIT = 24 * 1024 * 1024;
export const MEETING_UPLOAD_CHUNK = 512 * 1024;
export const MEETING_MAX_BYTES = 96 * 1024 * 1024;
export const MEETING_MAX_SECONDS = 7200;
export const MEETING_PREVIEW_SECONDS = 8;
export const MEETING_LIVE_DRAFT_MAX_LENGTH = 256_000;
export const MEETING_TRANSCRIPT_MAX_LENGTH = 2 * 1024 * 1024 + MEETING_LIVE_DRAFT_MAX_LENGTH + 1024;
export const MEETING_ASK_TRANSCRIPT_MAX_LENGTH = 512_000;
export const MEETING_ASK_QUESTION_MAX_LENGTH = 2_000;
export const MEETING_ASK_HISTORY_MAX_MESSAGES = 20;
export const MEETING_ASK_MESSAGE_MAX_LENGTH = 8_000;

export interface MeetingSettings {
  parakeetUrl: string;
  nemotronUrl: string;
  nemotronModel: string;
  /** Legacy settings accepted for older clients. */
  obsidianUrl?: string;
  obsidianVault?: string;
  /** A nonempty label opts in to learning from future chat dictations. */
  dictationVoiceLabel?: string;
}

export interface MeetingSetup extends MeetingSettings {
  configured: boolean;
  hasObsidianToken: boolean;
  voiceProfileSamples?: number;
  learnMeetingVoices?: boolean;
}

export type MeetingStage = 'uploading' | 'transcribing' | 'reviewing' | 'summarizing' | 'saving' | 'complete' | 'failed';

export interface MeetingJob {
  id: string;
  stage: MeetingStage;
  uploadedBytes: number;
  startedAt: string;
  transcript?: string;
  notePath?: string;
  noteUrl?: string;
  error?: string;
}

export interface MeetingNoteEntry {
  id: string;
  path: string;
  startedAt: string;
}

export interface MeetingNote extends MeetingNoteEntry {
  markdown: string;
  revision: number;
}

export interface MeetingSpeechSegment {
  start: number;
  speaker?: string;
  text: string;
}

export interface MeetingTranscriptReview {
  /** Save to Memory after transcription without waiting for manual review. */
  autoSave?: boolean;
  /** True when the live draft covers the recording and can be reviewed directly. */
  complete: boolean;
  /** The full live draft, or just the user's live edits when batch recovery is needed. */
  transcript: string;
}

export interface MeetingChatMessage {
  role: 'user' | 'assistant';
  content: string;
}

export interface MeetingChatRequest {
  /** Transcript snapshot (live lines or review text) sent fresh with every question. */
  transcript: string;
  question: string;
  /** Earlier Q&A in this meeting only; never persisted server-side. */
  history: MeetingChatMessage[];
}

export interface MeetingChatResponse {
  answer: string;
}

export const MEETING_ATTACHMENT_MAX_BYTES = 4 * 1024 * 1024;
export const MEETING_ATTACHMENTS_MAX_COUNT = 10;
export const MEETING_ATTACHMENTS_MAX_BYTES = 12 * 1024 * 1024;
export const MEETING_ATTACHMENT_MIME_TYPES = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'] as const;

export interface MeetingAttachmentInput {
  id: string;
  name: string;
  mimeType: string;
  /** Base64-encoded image bytes. */
  data: string;
}

export interface MeetingAttachment {
  id: string;
  name: string;
  mimeType: string;
  size: number;
}

export interface MeetingVoiceProfile {
  id: string;
  name: string | null;
  recordedAt: string;
  start: number;
}
