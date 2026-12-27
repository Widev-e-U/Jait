// @jait/shared — Session types
export interface SessionInfo {
  id: string;
  projectId: string | null;
  name: string | null;
  projectPath: string | null;
  status: "active" | "archived" | "deleted";
  createdAt: string;
  lastActiveAt: string;
  viewedAt: string | null;
  metadata: string | null; // JSON string
}

export interface AgentChatSummary {
  id: string;
  /** Null for a personal agent chat; set if the chat was later moved into a project. */
  projectId: string | null;
  createdAt: string;
  lastActiveAt: string;
  viewedAt: string | null;
  metadata: string | null;
  preview: string | null;
}

export interface SessionCreateParams {
  projectId?: string;
  name?: string;
  projectPath?: string;
}

export const AGENT_RUNTIME_STATES = [
  "idle", "queued", "halted", "running", "waiting", "blocked", "completed", "failed", "interrupted",
] as const;

export type AgentRuntimeState = (typeof AGENT_RUNTIME_STATES)[number];

/** Lightweight activity snapshot; startedAt comes from durable turn state. */
export interface AgentRuntime {
  running: boolean;
  startedAt: string | null;
  /** Optional for compatibility with gateways that still return the legacy snapshot. */
  state?: AgentRuntimeState;
}

/** A user prompt's position in the visible session transcript. */
export interface SessionPromptIndexEntry {
  id: string;
  index: number;
  preview: string;
  clientMessageId?: string;
}

export interface RunReview {
  recovery?: {
    records: Array<{ id: string; tool: string; execution: string | null; exit: number | null; outcome: "Succeeded" | "Failed" | "Outstanding" | "Unverified" }>;
    todos: Array<{ title: string; done: boolean }>;
    next: string;
    truncated: boolean;
  };
  state: string | null;
  requests: Array<{
    at: number;
    backend: string | null;
    model: string | null;
    tokens: number;
    compactedBytes: number;
    composition: { bytes: Record<string, number>; largestResults: [string, number][] };
  }>;
}
