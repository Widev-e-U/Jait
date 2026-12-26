import { createHash } from "node:crypto";
import type { ToolResult } from "../tools/contracts.js";

export interface ExecutionCheckpoint {
  calls: number;
  windowCalls: number;
  evidence: string[];
  windowProgress?: boolean;
  failures: Record<string, number>;
  infrastructureFailures?: number;
  failureByTool?: Record<string, string>;
  lastAction?: string;
  stopReason?: string;
}

/**
 * Checkpoint for an automatic continuation after an execution block: keep
 * lifetime calls and evidence (repeated reads still count as no progress)
 * but clear the stop reason and failure counters that ended the last turn.
 * The recovery attempt cap bounds how often this refresh happens.
 */
export function continuationCheckpoint(checkpoint?: ExecutionCheckpoint): ExecutionCheckpoint | undefined {
  if (!checkpoint?.stopReason?.startsWith("Execution blocked:")) return checkpoint;
  return { ...checkpoint, stopReason: undefined, failures: {}, failureByTool: {}, infrastructureFailures: 0, windowCalls: 0 };
}

/**
 * Whether a provider tool event is internal safety/policy/housekeeping telemetry
 * (such as Codex's Guardian Review or Muse Code's Context compacted events)
 * that should not consume execution-guard budget.
 */
export function isInternalTelemetryTool(tool: string, callId?: string): boolean {
  if (typeof callId === "string" && callId.startsWith("guardian_assessment:")) return true;
  const trimmed = tool.trim();
  return /^guardian[_.:]assessment/i.test(trimmed)
    || /^context[ _.:-]*compact(?:ed|ing|ion)?$/i.test(trimmed);
}

function extractCommandOutput(data: Record<string, unknown> | undefined): string {
  if (!data) return "";
  const parts: string[] = [];
  if (typeof data.output === "string" && data.output.length > 0) parts.push(data.output);
  if (typeof data.stdout === "string" && data.stdout.length > 0) parts.push(data.stdout);
  if (typeof data.stderr === "string" && data.stderr.length > 0) parts.push(data.stderr);
  return parts.join("\n");
}

function extractEvidence(data: Record<string, unknown> | undefined, message: string): string {
  if (typeof data?.content === "string") return data.content;
  const commandOutput = extractCommandOutput(data);
  if (commandOutput) return commandOutput;
  if (typeof data?.output === "string" || typeof data?.stdout === "string" || typeof data?.stderr === "string") {
    return "";
  }
  return JSON.stringify(data ?? message);
}

function unwrapMcpPayload(data: unknown): Record<string, unknown> | undefined {
  if (!data || typeof data !== "object") return undefined;
  const record = data as Record<string, unknown>;
  if (Array.isArray(record.content)) {
    for (const part of record.content) {
      if (part && typeof part === "object" && typeof (part as { text?: unknown }).text === "string") {
        try {
          const parsed = JSON.parse((part as { text: string }).text);
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            return parsed as Record<string, unknown>;
          }
        } catch {
          /* plain text MCP output */
        }
      }
    }
  }
  return record;
}

const NON_PROGRESS_TOOLS = /^(?:todo|jait\.todos|memory\.|tools\.|jait\.catalog)/;
const COORDINATION_TOOLS = /^(?:team\.chat|thread\.control|agent\.)/;
const THREAD_CONTROL_MUTATION_ACTIONS = new Set([
  "create", "start", "send", "steer", "stop", "interrupt", "resume", "delete", "create_pr",
]);

function isCoordinationMutation(canonicalTool: string, result: ToolResult): boolean {
  if (Array.isArray(result.changeFields) && result.changeFields.length > 0) return true;
  const raw = unwrapMcpPayload(result.data);
  const innerData = raw?.data && typeof raw.data === "object" && !Array.isArray(raw.data)
    ? raw.data as Record<string, unknown>
    : raw;
  const innerMessage = typeof raw?.message === "string" ? raw.message : result.message;
  if (Array.isArray(raw?.changeFields) && raw.changeFields.length > 0) return true;

  if (canonicalTool === "team.chat") {
    if (innerData && typeof innerData.message === "object" && innerData.message !== null) return true;
    if (/^(?:Posted to |Team goal recorded|Milestone updated|Team goal completed|Delivered to )/i.test(innerMessage)) {
      return true;
    }
    return false;
  }
  if (canonicalTool === "thread.control") {
    const action = typeof innerData?.action === "string" ? innerData.action : "";
    if (THREAD_CONTROL_MUTATION_ACTIONS.has(action)) return true;
    if (innerData && (typeof innerData.prUrl === "string" || typeof innerData.threadId === "string" || typeof innerData.thread === "object")) {
      return !/^(?:listed|fetched|retrieved|thread details|thread activities|thread status)/i.test(innerMessage);
    }
    return false;
  }
  if (canonicalTool === "agent.spawn" || canonicalTool === "agent.message") {
    return Boolean(innerData && (innerData.threadId || innerData.agentId || innerData.taskId || innerData.delivered));
  }
  if (canonicalTool === "agent.profiles") {
    return /^Agent (?:created|updated|deleted)/i.test(innerMessage);
  }
  if (canonicalTool === "agent.github") {
    return Boolean(innerData && (innerData.url || innerData.number || innerData.prUrl || innerData.issueUrl || innerData.updated));
  }
  return false;
}

/** Deterministic limits; aliases and model-generated status prose cannot reset them. */
export class ExecutionGuard {
  private state: ExecutionCheckpoint;
  private seen: Set<string>;
  private windowProgress = false;

  constructor(
    checkpoint?: ExecutionCheckpoint,
    private readonly maxCalls = Number.POSITIVE_INFINITY,
    private readonly windowSize = 20,
  ) {
    this.state = checkpoint ? { ...checkpoint, failures: { ...checkpoint.failures }, failureByTool: { ...checkpoint.failureByTool }, evidence: [...checkpoint.evidence] }
      : { calls: 0, windowCalls: 0, evidence: [], failures: {} };
    this.seen = new Set(this.state.evidence);
    this.windowProgress = this.state.windowProgress ?? false;
  }

  get stopReason(): string | undefined { return this.state.stopReason; }

  beforeCall(): string | undefined {
    if (this.stopReason) return this.stopReason;
    if (Number.isFinite(this.maxCalls) && this.state.calls >= this.maxCalls) {
      return this.stop(`Execution stopped at ${this.maxCalls} tool calls. Review the checkpoint before resuming.`);
    }
    this.state.calls++;
    this.state.windowCalls++;
    return undefined;
  }

  record(tool: string, result: ToolResult): string | undefined {
    if (this.stopReason) return this.stopReason;
    const data = result.data as Record<string, unknown> | undefined;
    const commandOutput = extractCommandOutput(data);
    const output = `${result.message}\n${commandOutput}`;
    const canonicalTool = tool
      .replace(/^(?:functions[._]|default_api:)/i, "")
      .replace(/^(?:mcp__.+?__|mcp_(?:jait_core|jait)_|mcp\.(?:jait_core|jait)\.|(?:jait_core|jait)[:/])/i, "")
      .replace(/_/g, ".");
    const commandTool = /^(?:execute|terminal\.run|jait\.terminal)$/.test(canonicalTool);
    // Missing optional files and guessed artifact paths do not mean that the
    // project is unavailable. Keep their individual failures bounded, but never
    // pool unrelated paths into the shared environment budget.
    const family = /ENOENT|no such file or directory/i.test(output) && !/not a git repository|invalid gitfile/i.test(output)
      ? undefined : failureFamily(output);
    const recoveryTool = commandTool ? "command" : canonicalTool;
    // A pipeline can hide an infrastructure error behind tail's successful exit.
    const hiddenFailure = commandTool && /^(?:(?:bash|sh|zsh|fish|bwrap|\/[^\s:]+): .*?(?:command not found|permission denied|operation not permitted)|Command '[^']+' not found|Error(?: \[ERR_MODULE_NOT_FOUND\])?: Cannot find (?:module|package)|fatal: not a git repository|No test files found)/im.test(output);
    const exitCode = typeof data?.exitCode === "number" ? data.exitCode
      : typeof data?.exit_code === "number" ? data.exit_code : undefined;
    const failed = !result.ok || (exitCode !== undefined && exitCode !== 0) || (hiddenFailure && !!family);
    this.state.lastAction = `${tool}: ${failed ? "failed" : "succeeded"}`;
    if (failed) {
      // Known infrastructure errors are shared across aliases and changed arguments.
      // Other failures stay scoped to the failing tool so a successful call on
      // that tool clears its retry counter instead of accumulating across the turn.
      const key = family ?? `tool:${recoveryTool}:${createHash("sha256").update(output.slice(0, 4000).replace(/call_[\w-]+|\b\d+\b/g, "#")).digest("hex")}`;
      this.state.failures[key] = (this.state.failures[key] ?? 0) + 1;
      if (family) {
        (this.state.failureByTool ??= {})[recoveryTool] = family;
        this.state.infrastructureFailures = (this.state.infrastructureFailures ?? 0) + 1;
        if (this.state.infrastructureFailures >= 6) return this.stop("Execution blocked: environment recovery exhausted six failed attempts. Escalate with the checkpoint before resuming.");
      }
      if (this.state.failures[key] >= 3) return this.stop(`Execution blocked: ${family ?? "the same tool failure"} persisted after two retries. Fix the underlying cause before resuming.`);
    } else {
      const recovered = this.state.failureByTool?.[recoveryTool];
      if (recovered) {
        this.state.infrastructureFailures = Math.max(0, (this.state.infrastructureFailures ?? 0) - (this.state.failures[recovered] ?? 0));
        delete this.state.failures[recovered];
        delete this.state.failureByTool![recoveryTool];
      }
      const toolFailurePrefix = `tool:${recoveryTool}:`;
      for (const existingKey of Object.keys(this.state.failures)) {
        if (existingKey.startsWith(toolFailurePrefix)) delete this.state.failures[existingKey];
      }
    }
    const countsAsProgress = !failed
      && !NON_PROGRESS_TOOLS.test(canonicalTool)
      && (!COORDINATION_TOOLS.test(canonicalTool) || isCoordinationMutation(canonicalTool, result));
    if (countsAsProgress) {
      // A new observation, successful edit, coordination mutation, or command
      // result is evidence. Repeated reads with different labels/ranges but
      // identical content are not progress.
      const evidence = extractEvidence(data, result.message);
      const hash = createHash("sha256").update(evidence.replace(/^\d+\t/gm, "")).digest("hex");
      if (evidence.trim() && !this.seen.has(hash)) {
        this.seen.add(hash);
        this.windowProgress = true;
      }
      if (family) delete this.state.failures[family];
    }
    if (this.state.windowCalls >= this.windowSize) {
      if (!this.windowProgress) return this.stop(`Execution blocked: ${this.windowSize} tool calls produced no new evidence, edits, or test results.`);
      this.state.windowCalls = 0;
      this.windowProgress = false;
    }
    return undefined;
  }

  snapshot(): ExecutionCheckpoint {
    return { ...this.state, windowProgress: this.windowProgress, failures: { ...this.state.failures }, failureByTool: { ...this.state.failureByTool }, evidence: [...this.seen].slice(-120) };
  }

  private stop(reason: string): string { this.state.stopReason = reason; return reason; }
}

function failureFamily(message: string): string | undefined {
  if (/preview is not shared with the agent/i.test(message)) return "Browser sharing required — use Share with agent in the chat browser card or preview tab";
  if (/Executable doesn't exist|Playwright unavailable|chromium not found in playwright/i.test(message)) return "Browser executable unavailable — configure an installed BROWSER_CHANNEL or install the Playwright browser";
  if (/not a git repository|invalid gitfile|\.git.*(?:not found|no such file)|unable to read.*git/i.test(message)) return "Git metadata unavailable";
  if (/source chat not found/i.test(message)) return "Thread sender identity unavailable";
  if (/ENOENT|no such file or directory/i.test(message)) return "Project path unavailable";
  if (/command (?:'[^']+'\s+)?not found|not recognized as (?:an internal|the name of a cmdlet)/i.test(message)) return "Required executable unavailable";
  if (/cannot find (?:module|package)|ERR_MODULE_NOT_FOUND|could not locate.*bindings/i.test(message)) return "Required dependency unavailable";
  if (/no test files found/i.test(message)) return "Test configuration unavailable";
  if (/permission denied|operation not permitted|EACCES/i.test(message)) return "Execution permission denied";
  if (/consent.*(?:timed? out|timeout)/i.test(message)) return "Tool consent unavailable";
  return undefined;
}
