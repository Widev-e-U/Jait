import type { JaitPageId } from "../capability-catalog.js";

/** Voice-assistant types (OpenAI Realtime API, bundled in Jait). */

export type VoiceAssistantStatus =
  | "disconnected"
  | "connecting"
  | "connected"
  | "reconnecting"
  | "listening"
  | "thinking"
  | "speaking"
  | "error";

export interface VoiceAssistantState {
  status: VoiceAssistantStatus;
  /** Whether local mic is capturing. */
  micActive: boolean;
  /** Whether the assistant is currently outputting audio. */
  assistantSpeaking: boolean;
  error?: string;
}

export type VoiceToolCallStatus = "running" | "approval_required" | "completed" | "failed";
export type VoiceApprovalTarget = "chat" | "device";

export interface VoiceToolCallActivity {
  callId: string;
  name: string;
  status: VoiceToolCallStatus;
  result?: string;
  /** Where the person needs to act for an approval_required state. */
  approvalTarget?: VoiceApprovalTarget;
}

export const VOICE_ASSISTANT_INITIAL_STATE: VoiceAssistantState = {
  status: "disconnected",
  micActive: false,
  assistantSpeaking: false,
};

export const DEFAULT_REALTIME_MODEL = "gpt-realtime-2.1-mini";
export const DEFAULT_REALTIME_VOICE = "marin";

// ── WebSocket protocol between browser ↔ gateway ────────────

export interface VoiceWorkspaceContext {
  page: JaitPageId;
  projectId: string | null;
  sessionId: string | null;
}

/** Messages the browser sends to the gateway. */
export type VoiceClientMessage =
  | { type: "workspace.context"; context: VoiceWorkspaceContext }
  | { type: "audio"; data: string }          // base64 PCM16 24kHz mono
  | { type: "wake_idle" }                     // wake word followed by silence
  | { type: "initial_text"; text: string }   // wake-word command captured before the live session
  | { type: "commit" }                        // force commit current audio buffer
  | { type: "audio.truncate"; itemId: string; contentIndex: number; audioEndMs: number }
  | { type: "interrupt" }                     // user barged in — cancel assistant speech
  | { type: "announce"; text: string }        // ask current voice session to report an update
  | { type: "chat.open" }
  | { type: "stop" };                         // end session

// A stable history row ID lets the live text stay in place when history catches up.
export const VOICE_TRANSCRIPT_MESSAGE_PREFIX = "voice-transcript-";

export interface VoiceTranscriptIdentity {
  id: string;
  createdAt: string;
}

/** Messages the gateway sends to the browser. */
export type VoiceServerMessage =
  | { type: "session.started" }
  | { type: "chat.session"; sessionId: string }
  | { type: "workspace.navigate"; page: JaitPageId }
  | { type: "audio"; data: string; itemId?: string; contentIndex?: number } // base64 PCM16 24kHz mono
  | { type: "audio.done" }                    // assistant finished speaking
  | { type: "audio.interrupt" }               // user interrupted — clear playback
  | { type: "transcript"; role: "user" | "assistant"; text: string; final: boolean; message?: VoiceTranscriptIdentity }
  | { type: "status"; status: VoiceAssistantStatus }
  | { type: "tool_call"; callId?: string; name: string; status: VoiceToolCallStatus; result?: string; approvalTarget?: VoiceApprovalTarget }
  | { type: "error"; message: string };
