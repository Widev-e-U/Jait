/**
 * Work ledger — the agent loop's own view of ready vs blocked work.
 *
 * Before this, the loop was a round barrier with no memory of its own:
 * a background terminal result told the *model* to "continue independent
 * work or end the turn", the model had to remember every terminalId /
 * executionId from chat context, and a plain-text reply ended the turn
 * at once — so a stuck background command routinely ended the turn even
 * while independent work remained. The duplicate-call guards then made
 * recovery worse: polling the same execution hit the lifetime cap, and
 * re-running a test after a fix counted against that same cap.
 *
 * The ledger fixes the loop, not the prompt. It records every yielded /
 * background execution from structured tool-result data, refreshes its
 * status from the background-command monitor (never from model polling),
 * derives READY work from the session todo list, and renders one compact
 * scheduler prompt the loop replaces each round. Guards consult it too:
 * inspect polls are exempt from the lifetime duplicate cap, repeated
 * unchanged polls are short-circuited locally, and a successful file
 * edit resets the repeat counters so "edit, then re-run the same test"
 * is progress, not a loop.
 */
import { createHash } from "node:crypto";
import type { TodoItem } from "./core/todo.js";

/** Structural view of a tracked execution, as the monitor reports it. */
export interface PendingExecutionView {
  terminalId: string;
  executionId: string;
  status: "running" | "completed" | "failed" | "timed_out" | "cancelled";
  output?: string;
  exitCode?: number | null;
  durationMs?: number;
}

export type TrackedExecutionStatus = PendingExecutionView["status"];

export interface TrackedExecution {
  terminalId: string;
  executionId: string;
  command: string;
  tool: string;
  status: TrackedExecutionStatus;
  exitCode: number | null;
  /** Round this loop first saw the execution. */
  startedRound: number;
  /** True when this loop's own tool call started the execution. */
  startedThisTurn: boolean;
  lastSeenRound: number;
  /** Round at which output last changed (progress), not merely last seen. */
  lastProgressRound: number;
  outputHash: string;
  outputLength: number;
  /** Explicit `terminal.execution` inspect polls served for this execution. */
  polls: number;
  /** Consecutive polls whose output was byte-identical to the previous view. */
  unchangedPolls: number;
  /** Ledger state version at the last poll; an edit since then re-arms polling. */
  pollStateVersion: number;
  /** Set when the execution settled and the model has not been told yet. */
  settledRound: number | null;
}

/** Rounds without output progress before a running execution reads as stalled. */
export const STALLED_AFTER_ROUNDS = 3;
/** Consecutive unchanged inspect polls after which the loop answers locally. */
export const UNCHANGED_POLL_LIMIT = 2;

const TERMINAL_TOOLS = new Set(["execute", "terminal.run", "jait.terminal", "terminal", "os.tool"]);
const POLL_TOOLS = new Set(["terminal.execution", "terminal_execution"]);
/** Tools whose success can change what another call returns (a fix, a write). */
const WORKSPACE_MUTATING_TOOLS = new Set(["edit", "file.write", "file.patch", "file_write", "file_patch"]);

export function isWorkspaceMutatingTool(toolName: string): boolean {
  return WORKSPACE_MUTATING_TOOLS.has(toolName);
}

/** True for a `terminal.execution` inspect (a poll), false for cancel/other tools. */
export function isExecutionPoll(toolName: string, args: unknown): boolean {
  if (!POLL_TOOLS.has(toolName)) return false;
  if (!args || typeof args !== "object" || Array.isArray(args)) return true;
  const action = (args as Record<string, unknown>).action;
  return action === undefined || action === "inspect";
}

function hashOutput(output: string): string {
  return createHash("sha256").update(output).digest("hex").slice(0, 16);
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function commandFromData(data: Record<string, unknown>, tool: string): string {
  const command = typeof data.command === "string" ? data.command : "";
  return command || tool;
}

export class WorkLedger {
  private readonly executions = new Map<string, TrackedExecution>();
  /** Bumped by every successful workspace edit; guards reset against it. */
  stateVersion = 0;

  private key(terminalId: string, executionId: string): string {
    return JSON.stringify([terminalId, executionId]);
  }

  private upsert(view: {
    terminalId: string; executionId: string; status: TrackedExecutionStatus;
    output?: string; exitCode?: number | null; command?: string; tool?: string;
  }, round: number, opts: { startedThisTurn?: boolean; poll?: boolean } = {}): TrackedExecution {
    const key = this.key(view.terminalId, view.executionId);
    const output = view.output ?? "";
    const outputHash = hashOutput(output);
    const existing = this.executions.get(key);
    if (!existing) {
      const entry: TrackedExecution = {
        terminalId: view.terminalId,
        executionId: view.executionId,
        command: view.command ?? view.tool ?? "command",
        tool: view.tool ?? "terminal",
        status: view.status,
        exitCode: view.exitCode ?? null,
        startedRound: round,
        startedThisTurn: opts.startedThisTurn === true,
        lastSeenRound: round,
        lastProgressRound: round,
        outputHash,
        outputLength: output.length,
        polls: opts.poll ? 1 : 0,
        unchangedPolls: 0,
        pollStateVersion: this.stateVersion,
        settledRound: view.status === "running" ? null : round,
      };
      this.executions.set(key, entry);
      return entry;
    }
    const progressed = outputHash !== existing.outputHash;
    if (progressed) {
      existing.lastProgressRound = round;
      existing.unchangedPolls = 0;
      existing.outputHash = outputHash;
      existing.outputLength = output.length;
    } else if (opts.poll) {
      existing.unchangedPolls++;
    }
    if (opts.poll) {
      existing.polls++;
      existing.pollStateVersion = this.stateVersion;
    }
    if (view.command) existing.command = view.command;
    existing.lastSeenRound = round;
    if (existing.status === "running" && view.status !== "running") {
      existing.settledRound = round;
    }
    existing.status = view.status;
    existing.exitCode = view.exitCode ?? existing.exitCode;
    if (opts.startedThisTurn) existing.startedThisTurn = true;
    return existing;
  }

  /**
   * Fold one executed tool result into the ledger. Returns the tracked
   * execution when the result carried terminal/execution ids, else null.
   * Completion inline (an exit code, no yield) settles the entry at once.
   */
  recordToolResult(input: {
    tool: string; data?: unknown; args?: unknown; round: number;
  }): TrackedExecution | null {
    const data = asRecord(input.data);
    if (!data) return null;
    const terminalId = typeof data.terminalId === "string" ? data.terminalId : "";
    const executionId = typeof data.executionId === "string" ? data.executionId : "";
    if (!terminalId || !executionId) return null;

    if (POLL_TOOLS.has(input.tool)) {
      // `terminal.execution` results *are* monitor snapshots.
      const status = typeof data.status === "string"
        ? data.status as TrackedExecutionStatus
        : "running";
      return this.upsert({
        terminalId, executionId, status,
        output: typeof data.output === "string" ? data.output : undefined,
        exitCode: typeof data.exitCode === "number" ? data.exitCode : null,
      }, input.round, { poll: isExecutionPoll(input.tool, input.args) });
    }

    const yielded = data.yielded === true || data.isBackground === true;
    const exitCode = typeof data.exitCode === "number" ? data.exitCode : null;
    const running = yielded && exitCode === null;
    const status: TrackedExecutionStatus = running
      ? "running"
      : data.timedOut === true
        ? "timed_out"
        : exitCode === 0 || exitCode === null
          ? "completed"
          : "failed";
    // A plain completed terminal result needs no ledger entry unless the
    // execution was already tracked (it may have yielded in an earlier round).
    if (!running && !TERMINAL_TOOLS.has(input.tool) && !this.executions.has(this.key(terminalId, executionId))) {
      return null;
    }
    if (!running && !this.executions.has(this.key(terminalId, executionId)) && exitCode !== null) {
      return null;
    }
    return this.upsert({
      terminalId, executionId, status,
      output: typeof data.output === "string" ? data.output : undefined,
      exitCode,
      command: commandFromData(data, input.tool),
      tool: input.tool,
    }, input.round, { startedThisTurn: running });
  }

  /** Refresh one execution from monitor ground truth (not a model poll). */
  recordSnapshot(view: PendingExecutionView, round: number): TrackedExecution {
    return this.upsert({
      terminalId: view.terminalId,
      executionId: view.executionId,
      status: view.status,
      output: view.output,
      exitCode: view.exitCode ?? null,
    }, round);
  }

  /** A successful edit/write: later identical calls may now return new data. */
  noteStateChange(): void {
    this.stateVersion++;
    for (const entry of this.executions.values()) entry.unchangedPolls = 0;
  }

  get(terminalId: string, executionId: string): TrackedExecution | undefined {
    return this.executions.get(this.key(terminalId, executionId));
  }

  running(): TrackedExecution[] {
    return [...this.executions.values()].filter((entry) => entry.status === "running");
  }

  /** Executions that started in this loop and are still running. */
  runningThisTurn(): TrackedExecution[] {
    return this.running().filter((entry) => entry.startedThisTurn);
  }

  settledUnconsumed(): TrackedExecution[] {
    return [...this.executions.values()].filter((entry) => entry.settledRound !== null);
  }

  private consumeSettled(): void {
    for (const entry of this.executions.values()) entry.settledRound = null;
  }

  isStalled(entry: TrackedExecution, round: number): boolean {
    return entry.status === "running" && round - entry.lastProgressRound >= STALLED_AFTER_ROUNDS;
  }

  /**
   * Whether another identical inspect poll would only re-read unchanged
   * output: enough unchanged polls and no workspace edit since the last one.
   */
  pollWouldRepeat(entry: TrackedExecution | undefined): boolean {
    return !!entry
      && entry.status === "running"
      && entry.unchangedPolls >= UNCHANGED_POLL_LIMIT
      && entry.pollStateVersion === this.stateVersion;
  }

  /** READY work: todo items not yet completed. */
  static readyTodos(todos: TodoItem[]): TodoItem[] {
    return todos.filter((todo) => todo.status !== "completed");
  }

  /**
   * The final-answer gate: ending the turn now would abandon independent
   * work that does not need the blocked result. Only executions this turn
   * started count — a server left running by an earlier turn must not
   * trap every later answer.
   */
  shouldBlockFinalAnswer(todos: TodoItem[]): boolean {
    return this.runningThisTurn().length > 0 && WorkLedger.readyTodos(todos).length > 0;
  }

  /** True when every tracked execution is settled and nothing is running. */
  get idle(): boolean {
    return this.running().length === 0;
  }

  /**
   * Render the scheduler prompt, or null when there is nothing to schedule
   * (no running and no freshly settled execution). Rendering consumes the
   * settled list: each completion is announced exactly once.
   */
  render(todos: TodoItem[], round: number): string | null {
    const running = this.running();
    const settled = this.settledUnconsumed();
    if (running.length === 0 && settled.length === 0) return null;
    this.consumeSettled();

    const ready = WorkLedger.readyTodos(todos);
    const lines = [
      "[WORK LEDGER — loop-generated, trust this over remembered ids]",
    ];
    if (running.length > 0) {
      lines.push("BLOCKED (still running; completion is automatic — do not rerun the command, do not poll terminal.execution, and do not end the turn just to wait while READY work remains):");
      for (const entry of running) {
        const stalled = this.isStalled(entry, round)
          ? `, no new output for ${round - entry.lastProgressRound} rounds (stalled — keep doing READY work; inspect once or cancel only if the result is truly needed and output has not moved)`
          : "";
        lines.push(`- \`${entry.command.slice(0, 120)}\` terminal ${entry.terminalId}, execution ${entry.executionId}, running since round ${entry.startedRound + 1}${stalled}`);
      }
    }
    if (settled.length > 0) {
      lines.push("SETTLED since the last update (use this result; do not rerun):");
      for (const entry of settled) {
        lines.push(`- \`${entry.command.slice(0, 120)}\` terminal ${entry.terminalId}, execution ${entry.executionId}: ${entry.status}${entry.exitCode !== null ? ` (exit ${entry.exitCode})` : ""}`);
      }
    }
    if (ready.length > 0) {
      lines.push("READY (independent work you can do now, in order):");
      for (const todo of ready.slice(0, 10)) {
        lines.push(`- [${todo.status === "in-progress" ? "~" : " "}] ${todo.title}`);
      }
      lines.push("Pick the next READY item and make its tool call now. If a READY item actually depends on a BLOCKED result, update the todo list to say so instead of waiting silently.");
    } else if (running.length > 0) {
      lines.push("READY: none tracked. If every remaining step needs a BLOCKED result, you may end the turn as a wait — completion will resume you automatically. Otherwise do the untracked next step now.");
    }
    return lines.join("\n");
  }
}
