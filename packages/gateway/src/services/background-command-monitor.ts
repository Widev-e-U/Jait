/**
 * Background command monitor.
 *
 * When the agent starts a long-running shell command in "background" mode
 * (e.g. `execute` / `terminal.run` with `isBackground: true` for a test run,
 * build, or one-shot task), the tool returns immediately so the agent can end
 * its turn. This monitor watches the persistent terminal for the OSC 633
 * shell-integration "command done" marker and, when the command finishes,
 * invokes a completion handler so the agent can be automatically re-triggered
 * to react to the result — instead of the user having to type "continue".
 *
 * Never-ending processes (servers, watchers) simply never emit the done marker,
 * so they never fire the handler (and are dropped after `maxWatchMs`).
 */

import { isShellPromptLine } from "../tools/shell-prompt.js";

/** Minimal terminal-surface contract the monitor needs (satisfied by TerminalSurface). */
export interface MonitorableSurface {
  addExitListener?(listener: (exitCode: number | null) => void): void;
  removeExitListener?(listener: (exitCode: number | null) => void): void;
  addOutputListener(listener: (data: string) => void): void;
  removeOutputListener(listener: (data: string) => void): void;
}

export interface BackgroundCommandResult {
  sessionId: string;
  terminalId: string;
  command: string;
  /** Exit code from OSC 633;D, or null when unavailable. */
  exitCode: number | null;
  /** Cleaned command output (OSC/ANSI stripped, echoed command removed, tail-truncated). */
  output: string;
  durationMs: number;
  timedOut?: boolean;
}

export type BackgroundCompletionHandler = (
  result: BackgroundCommandResult,
) => void | Promise<void>;

export interface TrackBackgroundCommandOptions {
  sessionId: string;
  terminalId: string;
  command: string;
  surface: MonitorableSurface;
  executionId?: string;
  onCancel?: () => void;
  onTimeout?: () => void;
  /** Optional sentinel printed by the terminal tool when shell integration is unavailable. */
  completionToken?: string;
  /** Terminal's shell, used to recognise (and strip) the trailing prompt. */
  shell?: string;
  /**
   * Stop watching after this long. Guards against never-ending processes
   * (servers/watchers) leaking listeners forever. Default 6 hours.
   */
  maxWatchMs?: number;
  /** Output already collected before a foreground wait yielded. */
  initialOutput?: string;
  startedAt?: number;
  /** Startup output for a still-pending tool call. */
  onOutput?: (raw: string) => void;
  /** Suppress a wake-up when completion is returned inline by the tool. */
  shouldNotify?: () => boolean;
  /** Called when the command completion marker is observed. */
  onComplete?: (result: { exitCode: number | null; output: string; timedOut?: boolean }) => void;
  /** Called once when the watcher completes, expires, or is cancelled. */
  onStop?: () => void;
}

// OSC 633;D;{exitCode} — command finished (exit code may be empty/negative).
// eslint-disable-next-line no-control-regex
const OSC_DONE_RE = /\x1b\]633;D;(-?\d*)(?:\x07|\x1b\\)/;
/** Any line mentioning the sentinel — the echoed `printf` as well as its output. */
const SENTINEL_TOKEN_RE = /__JAIT_BACKGROUND_DONE_[0-9a-f-]+__/;
/** The `. '<path>'` line used to source a multi-line command atomically. */
const SOURCED_SCRIPT_RE = /^\.\s+'[^']*jait-terminal[^']*'$/;

/**
 * Give up on a command after this long. Long builds and test suites routinely
 * run past 30 minutes (the previous value), and expiry is silent from the
 * agent's point of view — it is told it will be notified and then never is —
 * so the cap is deliberately generous.
 */
const DEFAULT_MAX_WATCH_MS = 6 * 60 * 60_000;
const MAX_OUTPUT_CHARS = 4000;
/** Hard cap on simultaneously-watched background commands (safety valve). */
const MAX_CONCURRENT_WATCHERS = 50;
const MAX_COMPLETED_EXECUTIONS = 100;
/**
 * How long to wait for the completion sentinel after the OSC 633;D marker
 * arrives. D is emitted by the shell's prompt hook, which runs *before* the
 * sentinel `printf` on the next input line, so the sentinel — which captures
 * `$?` directly — lands a few milliseconds later and is the more trustworthy
 * exit code of the two.
 */
const SENTINEL_GRACE_MS = 250;

/** Strip OSC 633 + ANSI, drop the echoed command line, and tail-truncate. */
export function extractCompletionOutput(raw: string, command: string, shell = ""): string {
  const out = raw
    // OSC 633 shell-integration sequences (A/B/C/D/E/P …)
    // eslint-disable-next-line no-control-regex
    .replace(/\x1b\]633;[A-Z][^\x07]*(?:\x07|\x1b\\)/g, "")
    // Remaining ANSI / OSC escape sequences
    // eslint-disable-next-line no-control-regex
    .replace(/\x1b(?:[@-Z\\-_]|\[[0-?]*[ -/]*[@-~]|\].*?(?:\x07|\x1b\\))/g, "")
    // eslint-disable-next-line no-control-regex
    .replace(/\x07/g, "")
    .replace(/\r\n/g, "\n")
    .replace(/\r/g, "");

  // Drop the sentinel's echoed `printf` line and its result line. The token is
  // unique per command, so matching it anywhere on a line is safe — and it
  // takes the trailing shell prompt with it, since the shell echoes both on
  // the same line.
  const lines = out.split("\n").filter((line) => !SENTINEL_TOKEN_RE.test(line));
  while (lines.length > 0 && lines[0]!.trim() === "") lines.shift();

  // Drop the first line if it is just the echoed command — or, for multi-line
  // commands, the `. '<script>'` line used to source them atomically.
  const cmdHead = command.trim().split("\n")[0]?.trim();
  if (lines.length > 0) {
    const head = lines[0]!.trim();
    if ((cmdHead && (head === cmdHead || head.endsWith(cmdHead))) || SOURCED_SCRIPT_RE.test(head)) {
      lines.shift();
    }
  }

  // The shell redraws its prompt once the command returns; that trailing
  // prompt is terminal furniture, not command output.
  while (lines.length > 0) {
    const last = lines[lines.length - 1]!;
    if (last.trim() !== "" && !isShellPromptLine(last, shell)) break;
    lines.pop();
  }

  let text = lines.join("\n").trim();
  if (text.length > MAX_OUTPUT_CHARS) {
    text = "…(truncated)\n" + text.slice(-MAX_OUTPUT_CHARS);
  }
  return text || "(no output)";
}

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export interface TerminalExecutionSnapshot {
  terminalId: string;
  executionId: string;
  status: "running" | "completed" | "failed" | "timed_out" | "cancelled";
  output: string;
  exitCode: number | null;
  durationMs: number;
}

interface ActiveWatcher {
  sessionId: string;
  terminalId: string;
  cancel: () => void;
  stop?: () => void;
  executionId: string;
  snapshot: () => TerminalExecutionSnapshot;
  onSettled?: (result: BackgroundCommandResult | null) => void;
}

type BackgroundExecutionDelegate = (execution: { terminalId: string; executionId: string }) =>
  ActiveWatcher["onSettled"];

class BackgroundCommandMonitor {
  private handler: BackgroundCompletionHandler | undefined;
  private onYield: ((sessionId: string, executionId: string) => void) | undefined;
  private readonly active = new Set<ActiveWatcher>();
  private readonly history = new Map<string, { sessionId: string; snapshot: TerminalExecutionSnapshot }>();

  private remember(sessionId: string, snapshot: TerminalExecutionSnapshot): void {
    const key = JSON.stringify([sessionId, snapshot.terminalId, snapshot.executionId]);
    this.history.delete(key);
    this.history.set(key, { sessionId, snapshot });
    if (this.history.size <= MAX_COMPLETED_EXECUTIONS) return;

    // Evict the oldest snapshot from the session holding the most entries so
    // a busy session cannot churn through the entire shared history.
    const counts = new Map<string, number>();
    for (const entry of this.history.values()) {
      counts.set(entry.sessionId, (counts.get(entry.sessionId) ?? 0) + 1);
    }
    const largestShare = Math.max(...counts.values());
    for (const [historyKey, entry] of this.history) {
      if (counts.get(entry.sessionId) === largestShare) {
        this.history.delete(historyKey);
        break;
      }
    }
  }

  recordCompletedExecution(sessionId: string, snapshot: TerminalExecutionSnapshot): void {
    this.remember(sessionId, snapshot);
  }

  inspectExecution(sessionId: string, terminalId: string, executionId: string): TerminalExecutionSnapshot | null {
    for (const entry of this.active) {
      if (entry.sessionId !== sessionId || entry.terminalId !== terminalId) continue;
      const snapshot = entry.snapshot?.();
      if (snapshot?.executionId === executionId) return snapshot;
    }
    return this.history.get(JSON.stringify([sessionId, terminalId, executionId]))?.snapshot ?? null;
  }

  /**
   * Every execution this session can still act on: live snapshots for
   * running commands, remembered snapshots for settled ones. The agent
   * loop's work ledger reads this each round so its view of blocked work
   * comes from ground truth instead of model polling.
   */
  listExecutions(sessionId: string): TerminalExecutionSnapshot[] {
    const byKey = new Map<string, TerminalExecutionSnapshot>();
    for (const entry of this.history.values()) {
      if (entry.sessionId === sessionId) {
        byKey.set(JSON.stringify([entry.snapshot.terminalId, entry.snapshot.executionId]), entry.snapshot);
      }
    }
    for (const entry of this.active) {
      if (entry.sessionId !== sessionId) continue;
      const snapshot = entry.snapshot?.();
      if (snapshot) byKey.set(JSON.stringify([snapshot.terminalId, snapshot.executionId]), snapshot);
    }
    return [...byKey.values()];
  }

  cancelExecution(sessionId: string, terminalId: string, executionId: string): TerminalExecutionSnapshot | null {
    for (const entry of this.active) {
      if (entry.sessionId !== sessionId || entry.terminalId !== terminalId) continue;
      const snapshot = entry.snapshot?.();
      if (snapshot?.executionId !== executionId) continue;
      entry.stop?.();
      entry.cancel();
      const cancelled = { ...snapshot, status: "cancelled" as const };
      this.remember(sessionId, cancelled);
      return cancelled;
    }
    return this.inspectExecution(sessionId, terminalId, executionId);
  }

  /**
   * Register the (single) handler invoked when a tracked background command
   * finishes. Returns an unregister function. A later call replaces the
   * previous handler.
   */
  setCompletionHandler(handler: BackgroundCompletionHandler): () => void {
    this.handler = handler;
    return () => {
      if (this.handler === handler) this.handler = undefined;
    };
  }

  setYieldHandler(handler: NonNullable<BackgroundCommandMonitor["onYield"]>): () => void {
    this.onYield = handler;
    return () => {
      if (this.onYield === handler) this.onYield = undefined;
    };
  }

  announceYield(sessionId: string, executionId: string): void {
    this.onYield?.(sessionId, executionId);
  }

  delegateExecutions(sessionId: string, create: BackgroundExecutionDelegate, executionId?: string): void {
    for (const entry of this.active) {
      if (entry.sessionId === sessionId && !entry.onSettled && (executionId === undefined || entry.executionId === executionId)) {
        entry.onSettled = create({ terminalId: entry.terminalId, executionId: entry.executionId });
      }
    }
  }

  private settleDelegate(entry: ActiveWatcher, result: BackgroundCommandResult | null): boolean {
    const notify = entry.onSettled;
    if (!notify) return false;
    queueMicrotask(() => notify(result));
    return true;
  }

  /** Number of commands currently being watched (for tests/introspection). */
  get activeCount(): number {
    return this.active.size;
  }

  /**
   * Whether a background command is still being watched in this terminal.
   * The idle reaper consults this so it never kills a PTY out from under a
   * command whose completion someone is waiting on.
   */
  hasWatcherForTerminal(terminalId: string): boolean {
    for (const entry of this.active) {
      if (entry.terminalId === terminalId) return true;
    }
    return false;
  }

  private invokeHandler(result: BackgroundCommandResult): void {
    const handler = this.handler;
    if (!handler) {
      console.warn(
        `[background-command] ${result.terminalId}: "${result.command.slice(0, 80)}" finished but no completion handler is registered — the agent will not be notified`,
      );
      return;
    }
    void Promise.resolve()
      .then(() => handler(result))
      .catch(() => {
        /* handler errors must not crash the caller */
      });
  }

  /**
   * Report a completion that was observed somewhere else — a remote node
   * watching its own child process, for example. The caller owns correlating
   * the result back to a trusted session; this only fans it out to the
   * completion handler.
   */
  reportCompletion(result: BackgroundCommandResult): void {
    this.invokeHandler(result);
  }

  /**
   * Track a background command that isn't backed by a `MonitorableSurface`
   * (e.g. a process spawned directly for an ACP agent's native `terminal/create`
   * request) via an exit promise instead of output-scanning.
   */
  trackExternal(options: {
    sessionId: string;
    terminalId: string;
    command: string;
    startedAt: number;
    exitPromise: Promise<{ exitCode: number | null; output: string; timedOut?: boolean }>;
    shouldNotify?: () => boolean;
    onCancel?: () => void;
    executionId?: string;
    getOutput?: () => string;
  }): boolean {
    if (this.active.size >= MAX_CONCURRENT_WATCHERS) return false;
    let cancelled = false;
    const entry: ActiveWatcher = {
      sessionId: options.sessionId,
      terminalId: options.terminalId,
      executionId: options.executionId ?? options.terminalId,
      snapshot: () => ({ terminalId: options.terminalId, executionId: options.executionId ?? options.terminalId,
        status: "running", output: (options.getOutput?.() ?? "").slice(-16_000), exitCode: null,
        durationMs: Date.now() - options.startedAt }),
      cancel: () => {
        cancelled = true;
        this.active.delete(entry);
        this.settleDelegate(entry, null);
        options.onCancel?.();
      },
    };
    this.active.add(entry);

    void options.exitPromise
      .then(({ exitCode, output, timedOut }) => {
        this.active.delete(entry);
        if (cancelled) return;
        this.remember(options.sessionId, { terminalId: options.terminalId,
          executionId: options.executionId ?? options.terminalId,
          status: timedOut ? "timed_out" : exitCode === 0 ? "completed" : "failed",
          exitCode, output: output.slice(-16_000), durationMs: Date.now() - options.startedAt });
        const result: BackgroundCommandResult = {
          sessionId: options.sessionId,
          terminalId: options.terminalId,
          command: options.command,
          exitCode,
          output,
          durationMs: Date.now() - options.startedAt,
          ...(timedOut ? { timedOut: true } : {}),
        };
        if (!this.settleDelegate(entry, result) && options.shouldNotify?.() !== false) this.invokeHandler(result);
      })
      .catch(() => {
        if (this.active.delete(entry)) this.settleDelegate(entry, null);
      });
    return true;
  }

  /**
   * Begin watching a background command for completion. Non-blocking: attaches
   * an output listener to the terminal surface and returns immediately.
   *
   * Returns `false` when the command is *not* being watched, so the caller can
   * tell the agent the truth instead of promising a notification that will
   * never arrive.
   */
  track(options: TrackBackgroundCommandOptions): boolean {
    if (this.active.size >= MAX_CONCURRENT_WATCHERS) {
      console.warn(
        `[background-command] refusing to watch "${options.command.slice(0, 80)}" — ` +
          `already watching ${this.active.size} commands (cap ${MAX_CONCURRENT_WATCHERS})`,
      );
      return false;
    }

    const startedAt = options.startedAt ?? Date.now();
    let raw = options.initialOutput ?? "";
    let finished = false;
    let graceTimer: ReturnType<typeof setTimeout> | null = null;
    let stopped = false;

    const cleanup = (result: BackgroundCommandResult | null = null) => {
      if (stopped) return;
      stopped = true;
      // Cancellation/expiry also ends in-flight output delivery.
      finished = true;
      if (timer) clearTimeout(timer);
      if (graceTimer) clearTimeout(graceTimer);
      try {
        options.surface.removeOutputListener(listener);
      } catch {
        /* surface already gone */
      }
      try { options.surface.removeExitListener?.(exitListener); } catch { /* surface already gone */ }
      this.active.delete(entry);
      try {
        options.onStop?.();
      } finally {
        this.settleDelegate(entry, result);
      }
    };

    const finish = (exitCode: number | null, timedOut = false) => {
      if (finished) return;
      finished = true;
      const output = extractCompletionOutput(raw, options.command, options.shell);
      this.remember(options.sessionId, { terminalId: options.terminalId,
        executionId: options.executionId ?? options.terminalId,
        status: timedOut ? "timed_out" : exitCode === 0 ? "completed" : "failed",
        output, exitCode, durationMs: Date.now() - startedAt });
      try {
        options.onComplete?.({ exitCode, output, ...(timedOut ? { timedOut: true } : {}) });
      } catch {
        // Completion bookkeeping must not prevent watcher cleanup or notification.
      }
      const result: BackgroundCommandResult = {
        sessionId: options.sessionId,
        terminalId: options.terminalId,
        command: options.command,
        exitCode,
        output,
        durationMs: Date.now() - startedAt,
        ...(timedOut ? { timedOut: true } : {}),
      };
      cleanup(result);

      if (!entry.onSettled && options.shouldNotify?.() !== false) this.invokeHandler(result);
    };

    const listener = (data: string) => {
      if (finished) return;
      raw = (raw + data).slice(-64_000);
      options.onOutput?.(raw);
      // onOutput can synchronously cancel this watcher.
      if (finished) return;

      // The sentinel echoes `$?` for the command itself, so it beats the OSC
      // marker whenever both are available.
      const tokenMatch = options.completionToken
        ? raw.match(new RegExp(`${escapeRegExp(options.completionToken)}:(-?\\d+)`))
        : null;
      if (tokenMatch) {
        const parsed = parseInt(tokenMatch[1]!, 10);
        finish(Number.isNaN(parsed) ? null : parsed);
        return;
      }

      const oscMatch = raw.match(OSC_DONE_RE);
      if (!oscMatch) return;

      const oscExit = oscMatch[1] ? parseInt(oscMatch[1], 10) : 0;
      const oscResult = Number.isNaN(oscExit) ? null : oscExit;

      // D has landed but the sentinel hasn't. Hold briefly — it runs on the
      // next input line and is only milliseconds behind.
      if (options.completionToken) {
        if (!graceTimer) graceTimer = setTimeout(() => finish(oscResult), SENTINEL_GRACE_MS);
        return;
      }
      finish(oscResult);
    };

    const timer = setTimeout(() => {
      console.warn(
        `[background-command] ${options.terminalId}: giving up on "${options.command.slice(0, 80)}" after ` +
          `${Math.round((options.maxWatchMs ?? DEFAULT_MAX_WATCH_MS) / 60_000)}min — no completion marker seen`,
      );
      if (options.onTimeout) {
        options.onTimeout();
        finish(null, true);
      } else cleanup();
    }, options.maxWatchMs ?? DEFAULT_MAX_WATCH_MS);
    const entry: ActiveWatcher = {
      sessionId: options.sessionId,
      terminalId: options.terminalId,
      cancel: cleanup,
      executionId: options.executionId ?? options.terminalId,
      stop: options.onCancel,
      snapshot: () => ({ terminalId: options.terminalId, executionId: options.executionId ?? options.terminalId,
        status: "running", output: extractCompletionOutput(raw, options.command, options.shell),
        exitCode: null, durationMs: Date.now() - startedAt }),
    };

    const exitListener = (exitCode: number | null) => finish(exitCode);
    options.surface.addOutputListener(listener);
    options.surface.addExitListener?.(exitListener);
    this.active.add(entry);
    if (raw) queueMicrotask(() => listener(""));
    return true;
  }

  /** Stop watching every background command for a session (e.g. on session close). */
  stopForSession(sessionId: string): void {
    for (const entry of [...this.active]) {
      if (entry.sessionId === sessionId) { entry.stop?.(); entry.cancel(); }
    }
  }

  /**
   * Silence and detach all background command watchers during gateway shutdown
   * so killing PTYs never emits fake exit-129 completions into shutting-down turns.
   */
  shutdown(): void {
    this.handler = undefined;
    for (const entry of [...this.active]) {
      entry.cancel();
    }
    this.active.clear();
  }

  clearForTests(): void {
    for (const entry of [...this.active]) entry.cancel();
    this.active.clear();
    this.handler = undefined;
    this.onYield = undefined;
    this.history.clear();
  }
}

/** Process-wide singleton, mirroring `interventionRunResumeRegistry`. */
export const backgroundCommandMonitor = new BackgroundCommandMonitor();
