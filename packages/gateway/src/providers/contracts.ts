/**
 * Provider Contracts — CLI agent provider abstraction.
 *
 * Supports Jait's native provider plus Agent Client Protocol-backed providers
 * such as "codex" and "claude-code".
 *
 * Each CLI provider can optionally connect to Jait's MCP server
 * to access custom tools (memory, cron, web, todo, etc.).
 */

import type {
  ProviderAuthStatus,
  ProviderId,
  ProviderInfo,
  ProviderLoginResult,
  ProviderLogoutResult,
  ProviderModelInfo,
  RuntimeMode,
} from "@jait/shared/types";

export type {
  ProviderAuthCapabilities,
  ProviderAuthInfo,
  ProviderAuthStatus,
  ProviderId,
  ProviderInfo,
  ProviderUpdateInfo,
  ProviderUpdateResult,
  ProviderLoginResult,
  ProviderLogoutResult,
  ProviderModelInfo,
  RuntimeMode,
} from "@jait/shared/types";

// ── Session lifecycle ────────────────────────────────────────────────

export type ProviderSessionStatus =
  | "idle"
  | "starting"
  | "running"
  | "completed"
  | "interrupted"
  | "error";

export interface ProviderSession {
  id: string;
  providerId: ProviderId;
  threadId: string;
  status: ProviderSessionStatus;
  runtimeMode: RuntimeMode;
  error?: string;
  startedAt?: string;
  completedAt?: string;
}

// ── Events emitted by CLI providers ──────────────────────────────────

export type ProviderEvent =
  | { type: "usage"; sessionId: string; usage: import("@jait/shared").ModelUsage }
  | { type: "session.started"; sessionId: string }
  | { type: "session.completed"; sessionId: string }
  | { type: "session.error"; sessionId: string; error: string }
  | { type: "turn.started"; sessionId: string; turnId?: string }
  | { type: "turn.completed"; sessionId: string }
  | { type: "token"; sessionId: string; content: string }
  | { type: "thinking"; sessionId: string; content: string }
  | { type: "tool.start"; sessionId: string; tool: string; args: unknown; callId?: string; parentCallId?: string }
  | { type: "tool.output"; sessionId: string; callId: string; content: string }
  | { type: "tool.result"; sessionId: string; tool: string; ok: boolean; message: string; callId?: string; parentCallId?: string; data?: unknown }
  | { type: "tool.approval-required"; sessionId: string; tool: string; args: unknown; requestId: string }
  | { type: "message"; sessionId: string; role: "assistant" | "user"; content: string }
  | { type: "activity"; sessionId: string; kind: string; summary: string; payload?: unknown }
  // The Jait provider's agent loop discarded a generation after streaming
  // (runaway repetition / replayed-reasoning loop); the receiving chat route
  // should truncate its token accumulator to these post-rollback lengths.
  | { type: "content_rollback"; sessionId: string; contentLength: number; segments: number }
  // A retryable provider failure (rate limit, overloaded) is being waited out
  // and the same turn re-issued. `attempt` is the retry number (1-based),
  // `retryAt` the epoch-ms deadline the UI counts down to.
  | {
      type: "provider_retry";
      sessionId: string;
      attempt: number;
      maxAttempts: number;
      delayMs: number;
      retryAt: number;
      reason: import("./provider-retry.js").ProviderRetryReason;
      message: string;
      detail?: string;
    };

// ── Provider interface ───────────────────────────────────────────────

/** Uploaded image bytes travel with the turn, including across remote nodes. */
export type ProviderTurnAttachment = string | { name: string; mimeType: string; data: string };

export interface CliProviderAdapter {
  readonly id: ProviderId;
  readonly providerType?: ProviderId;
  readonly ownerUserId?: string;
  readonly executionNodeId?: string;
  readonly info: ProviderInfo;

  /**
   * Check if the provider binary/service is available.
   * Updates `info.available` and returns the result.
   */
  checkAvailability(): Promise<boolean>;

  /**
   * List models available for this provider.
   * Returns an empty array if listing is not supported.
   */
  listModels?(): Promise<ProviderModelInfo[]>;

  /** Clear any cached model catalogue before a user-requested refresh. */
  resetModels?(): void;

  /**
   * Return current auth state plus supported auth actions.
   */
  getAuthStatus?(): Promise<ProviderAuthStatus>;

  /**
   * Start provider login. Device-login implementations should return the
   * verification URL and user code as soon as the CLI emits them while leaving
   * the CLI process alive to complete the login in the background.
   */
  startLogin?(): Promise<ProviderLoginResult>;

  /** Access only the private terminal belonging to this login attempt. */
  getLoginTerminal?(id: string): import("./provider-login-terminal.js").ProviderLoginTerminal | null;

  /**
   * Log out from the provider CLI.
   */
  logout?(): Promise<ProviderLogoutResult>;

  /**
   * Forward a code entered by the user to the running login process stdin.
   * Called when a login result has `requiresCodeInput: true`.
   */
  sendLoginInput?(input: string): void;

  /**
   * Start a provider session for a given thread.
   * The provider should spawn its CLI process and begin listening.
   */
  startSession(options: StartSessionOptions): Promise<ProviderSession>;

  /**
   * Send a user message / turn to an active session.
   */
  sendTurn(sessionId: string, message: string, attachments?: ProviderTurnAttachment[]): Promise<void>;

  /**
   * Deliver to the running turn. False leaves the message queued for a follow-up.
   * Native Jait callers may pin delivery to the id from turn.started.
   */
  steerTurn?(sessionId: string, message: string, expectedTurnId?: string, attachments?: ProviderTurnAttachment[]): Promise<boolean>;

  /** Whether an in-process session still exists. Omit for providers that can resume on demand. */
  hasSession?(sessionId: string): boolean;

  /**
   * Interrupt the current turn in a session.
   */
  interruptTurn(sessionId: string): Promise<void>;

  /**
   * Update the runtime mode on a running session so mid-turn switches between
   * Supervised and Full access take effect immediately.
   */
  setRuntimeMode?(sessionId: string, mode: RuntimeMode): void;

  /**
   * Respond to an approval request (supervised mode).
   */
  respondToApproval(sessionId: string, requestId: string, approved: boolean): Promise<void>;

  /**
   * Stop a session and kill the provider process. With `awaitExit`, the promise
   * settles only once the process and its descendants are gone. Providers that
   * cannot wait may ignore the option.
   */
  stopSession(sessionId: string, options?: { awaitExit?: boolean; shutdown?: boolean }): Promise<void>;

  /** Whether a retained local process still exists (idle sessions may expire). */
  hasSession?(sessionId: string): boolean;

  /**
   * Subscribe to events from this provider.
   * Returns an unsubscribe function.
   */
  onEvent(handler: (event: ProviderEvent) => void): () => void;

  dispose?(options?: { shutdown?: boolean }): Promise<void>;
}

export interface StartSessionOptions {
  threadId: string;
  /** Working directory for the agent */
  workingDirectory: string;
  /** Runtime mode */
  mode: RuntimeMode;
  /** Model to use (provider-specific) */
  model?: string;
  /** Provider-specific reasoning/thinking effort value */
  reasoningEffort?: string;
  /** Environment variables to pass to the CLI process */
  env?: Record<string, string>;
  /** MCP server configs the CLI should connect to */
  mcpServers?: McpServerRef[];
}

/** Reference to an MCP server the CLI provider should connect to */
export interface McpServerRef {
  /** Server name */
  name: string;
  /** Transport: stdio command, Streamable HTTP URL, or legacy SSE URL */
  transport: "stdio" | "http" | "sse";
  /** For stdio: command to run */
  command?: string;
  args?: string[];
  /** For SSE: URL to connect to */
  url?: string;
  /** Env vars for the MCP server process */
  env?: Record<string, string>;
  /**
   * For http/sse: headers to send with every request — the only way to
   * authenticate a remote MCP server, since `env` applies to spawned stdio
   * processes and means nothing over HTTP.
   */
  headers?: Record<string, string>;
}
