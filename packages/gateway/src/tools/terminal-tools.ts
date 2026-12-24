/**
 * Terminal Tools — persistent-terminal edition (OSC 633 shell integration)
 *
 * terminal.run    — execute a command in a persistent interactive terminal (like VS Code)
 * terminal.stream — start a new interactive terminal
 *
 * Commands run inside a real, visible terminal that the user can open and
 * interact with in the frontend.  Output is captured via OSC 633 escape
 * sequences emitted by the shell integration scripts — the command itself
 * is sent unmodified.
 *
 * Terminals persist between commands (up to 10 globally — oldest is
 * stopped when the limit is exceeded).
 */

import { runSandboxBackgroundTerminal } from "./sandbox-background-terminal.js";
import { escapeRegExp } from "../lib/small-utils.js";
import type { ToolDefinition, ToolContext, ToolResult, ToolPropertySchema } from "./contracts.js";
import type { SurfaceRegistry } from "../surfaces/registry.js";
import { uuidv7 } from "../db/uuidv7.js";
import type { TerminalSurface } from "../surfaces/terminal.js";
import { RemoteTerminalSurface } from "../surfaces/remote-terminal.js";
import { SandboxManager, type SandboxMountMode } from "../security/sandbox-manager.js";
import type { WsControlPlane } from "../ws.js";
import { TERMINAL_EXECUTION_HISTORY_LIMIT, type TerminalExecutionPayload } from "@jait/shared";
import type { SecretInputService } from "../services/secret-input.js";
import type { UserSecretService } from "../services/user-secrets.js";
import {
  createSshRunTool,
  type SshPtyFactory,
  type SshRunInput,
} from "./ssh-tools.js";
import { backgroundCommandMonitor, extractCompletionOutput } from "../services/background-command-monitor.js";
import { backgroundWaitKey, sessionWaits, terminalWaitKey } from "../services/session-waits.js";
import { isShellPromptLine } from "./shell-prompt.js";
import {
  commandOutputFilteringEnabled,
  compressCommandOutput,
} from "./command-output-filters.js";
import { commandSyntaxError } from "../lib/command-syntax.js";
import { resolveCommandYieldMs } from "../lib/command-wait.js";
import { resolveCommandTimeoutMs } from "../lib/command-timeout.js";
import { existsSync, writeFileSync, unlinkSync, mkdirSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { platform } from "node:os";
import { runWindowsElevatedCommand } from "./windows-elevation.js";

// ── Constants ────────────────────────────────────────────────────

const MAX_TERMINALS = 24;
export const MAX_TERMINAL_TOOL_OUTPUT_CHARS = 16_000;
const TERMINAL_OUTPUT_TRUNCATION_MARKER = "\n…(middle truncated)…\n";
const SANDBOX_PROJECT_PATH = "/project";

/**
 * Per-line ceiling for output handed to the model. A single unbounded line is
 * the cheap way to burn a whole model context: one `grep -nE ... | head -100`
 * over a minified bundle, a `.map` file, a lockfile or a one-line JSON dump
 * returns hundreds of thousands of chars on *one* line, and head/tail
 * truncation then keeps a useless slice of it. Long lines are therefore
 * elided mid-line before any character budget is applied.
 */
export const MAX_TERMINAL_TOOL_LINE_CHARS = 2_000;
const TERMINAL_LINE_HEAD_CHARS = 700;
const TERMINAL_LINE_TAIL_CHARS = 200;
/** Larger ceilings for the chat-card replay: the user asked for the output, the model did not. */
export const MAX_TERMINAL_UI_ECHO_CHARS = 200_000;
const MAX_TERMINAL_UI_ECHO_LINE_CHARS = 8_000;
/** Only bother measuring output that is big enough to be suspicious. */
const TERMINAL_OUTPUT_STATS_MIN_CHARS = 8_000;
/** Output this large, or with a line this long, is nearly always generated noise. */
const TERMINAL_OUTPUT_FLOOD_CHARS = 60_000;
const TERMINAL_OUTPUT_FLOOD_LINE_CHARS = 5_000;

/**
 * Collapse oversized single lines, keeping the start and (when the budget
 * allows) the end so a match's head and trailing context both stay visible.
 */
export function collapseLongTerminalLines(
  output: string,
  maxLineChars = MAX_TERMINAL_TOOL_LINE_CHARS,
  elisionSuffix = "",
): string {
  if (maxLineChars <= 0) return output;
  // Cheap bail-out: nothing to do when no line can possibly exceed the limit.
  if (output.length <= maxLineChars) return output;

  let changed = false;
  const lines = output.split("\n").map((line) => {
    if (line.length <= maxLineChars) return line;
    changed = true;
    const headChars = Math.min(TERMINAL_LINE_HEAD_CHARS, Math.max(0, maxLineChars - 40));
    let budget = maxLineChars - headChars;
    const tailChars = budget > 0
      ? Math.max(0, Math.min(TERMINAL_LINE_TAIL_CHARS, budget - 1))
      : 0;
    budget -= tailChars;
    const elided = line.length - headChars - tailChars;
    const marker = `…(line truncated: ${elided} chars elided)…`;
    return line.slice(0, headChars) + marker + elisionSuffix + line.slice(line.length - tailChars);
  });
  return changed ? lines.join("\n") : output;
}

function truncateMiddleChars(output: string, maxChars: number): string {
  if (output.length <= maxChars) return output;
  if (maxChars <= 0) return "";
  if (maxChars <= TERMINAL_OUTPUT_TRUNCATION_MARKER.length) {
    return output.slice(0, maxChars);
  }

  const retainedChars = maxChars - TERMINAL_OUTPUT_TRUNCATION_MARKER.length;
  const headChars = Math.ceil(retainedChars / 2);
  const tailChars = retainedChars - headChars;
  return output.slice(0, headChars)
    + TERMINAL_OUTPUT_TRUNCATION_MARKER
    + output.slice(output.length - tailChars);
}

/**
 * Keep both command setup/errors and the most recent output without flooding
 * model context: long lines are elided first, then the whole text is bounded.
 */
export function truncateTerminalToolOutput(
  output: string,
  maxChars = MAX_TERMINAL_TOOL_OUTPUT_CHARS,
): string {
  return truncateMiddleChars(collapseLongTerminalLines(output), maxChars);
}

/**
 * Same bounding for the ANSI copy replayed into the chat card. The elision
 * suffix resets SGR state so a slice through a colour sequence cannot bleed
 * into the rest of the card.
 */
export function truncateTerminalAnsiEcho(
  output: string,
  maxChars = MAX_TERMINAL_UI_ECHO_CHARS,
): string {
  return truncateMiddleChars(
    collapseLongTerminalLines(output, MAX_TERMINAL_UI_ECHO_LINE_CHARS, "\x1b[0m"),
    maxChars,
  );
}

/**
 * The PTY capture handed to the model normally starts with the shell's own echo
 * of the command (prompt + auto-injected env preamble) and then repeats the
 * command output verbatim — so a flooding command costs its output twice. When
 * the capture provably ends with exactly the same body that `output` already
 * carries, only the echo prefix is kept. Screens that genuinely differ (pagers,
 * interactive prompts) are left untouched.
 */
export function dedupeTerminalEchoForModel(terminalOutput: string, output: string): string {
  const body = output.trimEnd();
  if (!body) return terminalOutput;

  const capture = terminalOutput.trimEnd();
  if (capture === body) return "";
  if (!capture.endsWith(body)) return terminalOutput;
  return capture.slice(0, capture.length - body.length);
}

export interface TerminalOutputStats {
  totalChars: number;
  lineCount: number;
  longestLineChars: number;
}

export function measureTerminalOutput(output: string): TerminalOutputStats {
  let lineCount = 1;
  let longestLineChars = 0;
  let currentLineChars = 0;
  for (let index = 0; index < output.length; index += 1) {
    if (output.charCodeAt(index) === 10) {
      if (currentLineChars > longestLineChars) longestLineChars = currentLineChars;
      lineCount += 1;
      currentLineChars = 0;
    } else {
      currentLineChars += 1;
    }
  }
  if (currentLineChars > longestLineChars) longestLineChars = currentLineChars;
  return { totalChars: output.length, lineCount, longestLineChars };
}

/** `null` for output small enough that measuring it is pointless. */
export function terminalOutputStatsFor(output: string): TerminalOutputStats | null {
  return output.length >= TERMINAL_OUTPUT_STATS_MIN_CHARS ? measureTerminalOutput(output) : null;
}

/**
 * Floods are almost never information — they are minified bundles, source maps,
 * lockfiles or single-line data. Detecting one lets the tool tell the model what
 * it just did and how to narrow the command next time.
 */
export function describeTerminalOutputFlood(stats: TerminalOutputStats): string | null {
  const tooLong = stats.longestLineChars > TERMINAL_OUTPUT_FLOOD_LINE_CHARS;
  if (!tooLong && stats.totalChars <= TERMINAL_OUTPUT_FLOOD_CHARS) return null;

  const parts = [
    `${stats.totalChars.toLocaleString("en-US")} chars`,
    `${stats.lineCount.toLocaleString("en-US")} lines`,
  ];
  if (tooLong) parts.push(`longest line ${stats.longestLineChars.toLocaleString("en-US")} chars`);
  const hint = tooLong
    ? " — that is a generated/minified or single-line file; narrow the command (paths, --include/--exclude, per-file head) or use the search/read tools instead of dumping it"
    : " — scope the command with paths, --include/--exclude, or head/tail";
  return `output flood (${parts.join(", ")})${hint}`;
}
const INTERACTIVE_PROMPT_PATTERNS = [
  /\[sudo\]\s+password\s+for\s+[^:]+:/i,
  /password:\s*$/im,
  /enter\s+passphrase\s+for\s+key/i,
  /verification\s+code:\s*$/im,
  /press\s+enter\s+to\s+continue/i,
];

/** Patterns that indicate a terminal pager (less, more, man) is waiting for input */
const PAGER_PROMPT_PATTERNS = [
  /\(END\)\s*$/m,
  /press\s+RETURN/i,
  /No\s+next\s+tag/i,
  /Use\s+old\s+bottom/i,
  /\.{3}skipping\.{3}/i,
  /lines?\s+\d+-\d+/i,
  // lone ":" at the very end of output (less default prompt)
  /:\s*$/m,
];
const SECRET_INPUT_PROMPT_PATTERNS = INTERACTIVE_PROMPT_PATTERNS.filter(
  (pattern) => !pattern.source.includes("press\\s+enter"),
);

/**
 * Bound on interactive secret requests per command execution. sudo and
 * OpenSSH both allow three attempts before failing on their own, so a
 * mistyped password gets retried while a wedged prompt cannot spin forever.
 */
const MAX_SECRET_ATTEMPTS = 3;

/**
 * Output phrases indicating a secret was rejected and the program re-asked
 * (sudo's "Sorry, try again.", OpenSSH's "Permission denied, please try
 * again.", PAM's "Authentication failure", Windows logon errors). Used to
 * word the retry dialog; detection itself only needs the re-appeared prompt.
 */
const SECRET_RETRY_HINT_PATTERNS = [
  /try again/i,
  /authentication (?:failure|failed)/i,
  /(?:incorrect|wrong|invalid|bad)\s+(?:password|passphrase|pin|credentials)/i,
  /logon failure/i,
];

// ── Session → terminal mapping ───────────────────────────────────

/** sessionId → terminalId of the session's "default" terminal */
const sessionTerminalMap = new Map<string, string>();

type ManagedTerminalSurface = TerminalSurface | RemoteTerminalSurface;

export interface ManagedTerminalExecution {
  command: string;
  actionId: string;
  startedAt: string;
  completedAt: string | null;
  outputOffset: number;
  outputEndOffset: number | null;
  output: string | null;
  isBackground: boolean;
  watched: boolean | null;
}

const MAX_TERMINAL_HISTORY_ENTRIES = 100;
const managedTerminalExecutions = new Map<string, ManagedTerminalExecution>();
const managedTerminalExecutionHistory = new Map<string, ManagedTerminalExecution[]>();

export function getManagedTerminalExecution(terminalId: string): ManagedTerminalExecution | null {
  return managedTerminalExecutions.get(terminalId) ?? null;
}

export function getManagedTerminalExecutions(terminalId: string): ManagedTerminalExecution[] {
  return managedTerminalExecutionHistory.get(terminalId) ?? [];
}

/**
 * The wire form of an execution: everything a tool card needs to attach a live
 * terminal, minus `output` — the client replays the real bytes off the terminal
 * stream, so echoing a completed command's whole output here would only bloat
 * the event.
 */
export function toTerminalExecutionPayload(
  terminalId: string,
  execution: ManagedTerminalExecution | null,
): TerminalExecutionPayload {
  if (!execution) return { terminalId, execution: null };
  const { output: _output, ...rest } = execution;
  return { terminalId, execution: rest };
}

function setManagedTerminalExecution(
  terminalId: string,
  context: ToolContext,
  command: string,
  outputOffset: number,
  isBackground: boolean,
  watched: boolean | null,
  ws?: WsControlPlane,
): void {
  const execution: ManagedTerminalExecution = {
    command,
    actionId: context.actionId,
    startedAt: new Date().toISOString(),
    completedAt: null,
    outputOffset,
    outputEndOffset: null,
    output: null,
    isBackground,
    watched,
  };
  managedTerminalExecutions.set(terminalId, execution);
  // Pushed before the command is written to the PTY so the card is already
  // attached when the first byte of output arrives.
  ws?.broadcastTerminalExecution(
    context.sessionId,
    context.userId,
    toTerminalExecutionPayload(terminalId, execution),
  );
}

function clearManagedTerminalExecution(
  terminalId: string,
  actionId: string,
  context?: ToolContext,
  ws?: WsControlPlane,
): void {
  if (managedTerminalExecutions.get(terminalId)?.actionId !== actionId) return;
  managedTerminalExecutions.delete(terminalId);
  if (context) {
    ws?.broadcastTerminalExecution(
      context.sessionId,
      context.userId,
      toTerminalExecutionPayload(terminalId, null),
    );
  }
}

function completeManagedTerminalExecution(
  terminalId: string,
  actionId: string,
  outputEndOffset: number,
  output: string,
  context?: ToolContext,
  ws?: WsControlPlane,
): ManagedTerminalExecution | null {
  const active = managedTerminalExecutions.get(terminalId);
  if (!active || active.actionId !== actionId) return null;

  const completed: ManagedTerminalExecution = {
    ...active,
    completedAt: new Date().toISOString(),
    outputEndOffset,
    output,
    watched: active.isBackground ? false : active.watched,
  };
  managedTerminalExecutions.delete(terminalId);
  if (context) {
    ws?.broadcastTerminalExecution(
      context.sessionId,
      context.userId,
      toTerminalExecutionPayload(terminalId, completed),
    );
  }
  if (!active.isBackground) return completed;

  const history = [...(managedTerminalExecutionHistory.get(terminalId) ?? []), completed]
    .slice(-TERMINAL_EXECUTION_HISTORY_LIMIT);
  managedTerminalExecutionHistory.delete(terminalId);
  managedTerminalExecutionHistory.set(terminalId, history);
  while (managedTerminalExecutionHistory.size > MAX_TERMINAL_HISTORY_ENTRIES) {
    const oldestTerminalId = managedTerminalExecutionHistory.keys().next().value;
    if (typeof oldestTerminalId !== "string") break;
    managedTerminalExecutionHistory.delete(oldestTerminalId);
  }
  return completed;
}

function getTerminalOutputOffset(surface: ManagedTerminalSurface): number {
  if ("getOutputOffset" in surface && typeof surface.getOutputOffset === "function") {
    return surface.getOutputOffset();
  }
  return 0;
}

/**
 * End boundary for a just-finished command's terminal-output slice: the
 * chunk after the last OSC 633;D "command finished" marker. Shells with
 * integration markers frequently deliver that marker TOGETHER with the next
 * prompt redraw in the same PTY read — using the live chunk count as the end
 * offset then leaks the next prompt into the toolcard. Returning `null` means
 * no D marker was seen (shells without integration / non-PTY output), and the
 * caller keeps the settle-based boundary.
 *
 * `startOffset` is the chunk count captured BEFORE the command ran. A pinned
 * marker at or before that point belongs to a PREVIOUS command (e.g. a timed
 * out command whose own D marker never arrived) and must not be used — using
 * it would clip the current command's output to an empty or stale slice.
 */
export function getTerminalCommandDoneEndOffset(
  surface: ManagedTerminalSurface,
  startOffset: number,
): number | null {
  if (
    "getCommandDoneEndOffset" in surface
    && typeof surface.getCommandDoneEndOffset === "function"
  ) {
    const doneEnd = surface.getCommandDoneEndOffset();
    if (doneEnd > startOffset && doneEnd <= getTerminalOutputOffset(surface)) {
      return doneEnd;
    }
  }
  return null;
}

function sessionTerminalKey(context: ToolContext): string {
  const nodeId = context.executionNodeId && context.executionNodeId !== "gateway"
    ? context.executionNodeId
    : "gateway";
  return `${nodeId}:${context.sessionId}`;
}

// ── Helpers ──────────────────────────────────────────────────────

/** Strip ANSI escape sequences from PTY output for clean text */
function stripAnsi(s: string): string {
  // The OSC branch must come before the single-char branch: `[@-Z\\-_]`
  // also matches `ESC ]`, which would eat only the introducer and leave the
  // window-title payload ("0;user@host: dir") visible in the output.
  // eslint-disable-next-line no-control-regex
  return s.replace(/\x1B(?:\][^\x07\x1b]*(?:\x07|\x1b\\)|\[[0-?]*[ -/]*[@-~]|[@-Z\\-_])/g, "");
}

/** Strip OSC 633 sequences + ANSI + stray BEL from a PTY chunk for safe display */
function cleanChunk(s: string): string {
  // Remove OSC 633 shell-integration sequences (contain BEL \x07 which causes system beep)
  let out = s.replace(/\x1b\]633;[A-Z][^\x07]*(?:\x07|\x1b\\)/g, "");
  // Remove remaining ANSI escape sequences
  out = stripAnsi(out);
  // Remove any stray BEL characters
  out = out.replace(/\x07/g, "");
  // Normalise carriage returns
  out = out.replace(/\r\n/g, "\n").replace(/\r/g, "");
  return out;
}

/**
 * Sibling of {@link cleanChunk} for output that will be replayed through xterm
 * in the chat card rather than shown as plain text.
 *
 * `cleanChunk` strips SGR sequences, which is exactly what erases the colours,
 * bold and cursor addressing of a settled terminal card — leaving it a flat grey
 * block instead of a faithful replay of what the user watched live. Only the
 * sequences that MUST go are removed here: OSC 633 shell-integration markers
 * (their payload leaks as visible junk) and stray BEL characters (they beep).
 * Everything else — SGR colour, `\r` carriages used by progress bars, and even
 * an OSC window-title — is preserved so xterm can render it verbatim.
 */
function cleanChunkPreservingSgr(s: string): string {
  return s
    .replace(/\x1b\]633;[A-Z][^\x07]*(?:\x07|\x1b\\)/g, "")
    .replace(/\x07/g, "");
}

function hasShellPrompt(rawOutput: string, shell: string): boolean {
  const cleaned = stripAnsi(rawOutput).replace(/\r/g, "");
  const lines = cleaned
    .split("\n")
    .map((line) => line.replace(/^[^\x07]*\x07/, "").trim())
    .filter(Boolean);
  const lastLine = lines[lines.length - 1] ?? "";
  return isShellPromptLine(lastLine, shell);
}

function inferFallbackExitCode(rawOutput: string): number {
  const cleaned = stripAnsi(rawOutput).replace(/\r/g, "");
  if (/command (?:'[^']+'\s+)?not found|not recognized as (?:an internal|the name of a cmdlet)|No such file or directory/i.test(cleaned)) {
    return 127;
  }
  if (/permission denied|access is denied/i.test(cleaned)) {
    return 126;
  }
  return 0;
}

export function rewriteProjectPathForSandboxCommand(command: string, projectRoot: string): string {
  const root = projectRoot.trim();
  if (!root) return command;
  const escapedRoot = escapeRegExp(root);
  const rootPattern = new RegExp(
    `(?<![A-Za-z0-9._~\\\\/-])${escapedRoot}(?=$|[\\\\/\\s"'\\\`:;,|&()\\[\\]{}<>])`,
    "g",
  );
  return command.replace(rootPattern, SANDBOX_PROJECT_PATH);
}

export function detectInteractivePrompt(output: string): boolean {
  if (!output) return false;
  return INTERACTIVE_PROMPT_PATTERNS.some((pattern) => pattern.test(output));
}

/** Detect if the output ends with a pager prompt (less/more/man) */
export function detectPagerPrompt(output: string): boolean {
  if (!output) return false;
  const cleaned = stripAnsi(output).replace(/\r/g, "");
  return PAGER_PROMPT_PATTERNS.some((pattern) => pattern.test(cleaned));
}

function getInteractivePromptLabel(output: string): string | null {
  const cleaned = stripAnsi(output).replace(/\r/g, "");
  const promptLine = cleaned.slice(cleaned.lastIndexOf("\n") + 1).trim();
  if (!promptLine) return null;
  return SECRET_INPUT_PROMPT_PATTERNS.some((pattern) => pattern.test(promptLine))
    ? promptLine
    : null;
}

function isPowerShellShell(shell: string): boolean {
  return /(^|[\\/])(pwsh|powershell)(\.exe)?$/i.test(shell);
}

/** True when the shell is cmd.exe — no safe way to prefix env assignments. */
export function isCmdShell(shell: string): boolean {
  return /cmd(\.exe)?$/i.test(shell.trim());
}

/**
 * Env values that keep pagers and editors from hijacking agent commands.
 * Agent commands run inside a real PTY, so git, man, and friends happily open
 * `less`/`vim` and block until the timeout. These values make them behave like
 * a non-interactive pipe instead:
 *   PAGER/MANPAGER/GIT_PAGER=cat    — dump and exit instead of paging
 *   LESS=-FRX                       — even an explicit `less` exits immediately
 *                                     (F:quit-if-one-screen X:no-init), no
 *                                     repaint on Ctrl+C (R)
 *   EDITOR/VISUAL/GIT_EDITOR/…=true — `true` exits 0 immediately; combined
 *                                     with GIT_MERGE_AUTOEDIT=no, `git commit`
 *                                     / rebase / tag editors become no-ops
 *                                     instead of full-screen vim
 */
export const AGENT_TERMINAL_ENV_POSIX = [
  "PAGER=cat",
  "MANPAGER=cat",
  "GIT_PAGER=cat",
  "LESS=-FRX",
  "EDITOR=true",
  "VISUAL=true",
  "GIT_EDITOR=true",
  "SUDO_EDITOR=true",
  "GIT_MERGE_AUTOEDIT=no",
  "SVN_EDITOR=true",
  "HGEDITOR=true",
  "CVSEDITOR=true",
] as const;

/** The same values in PowerShell's `$env:NAME = 'value'` assignment syntax. */
export const AGENT_TERMINAL_ENV_PWSH = AGENT_TERMINAL_ENV_POSIX.map((entry) => {
  const eq = entry.indexOf("=");
  return `$env:${entry.slice(0, eq)} = '${entry.slice(eq + 1)}'`;
});

/** Environment names must be plain shell identifiers before we export them. */
const AGENT_ENV_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

function quotePosixEnvValue(value: string): string {
  return `'${value.replace(/'/g, `'\\''`)}'`;
}

function quotePwshEnvValue(value: string): string {
  return `'${value.replace(/'/g, "''")}'`;
}

/**
 * Render extra identity env (e.g. a per-agent GitHub App installation token)
 * as shell assignments for the given shell. Values are always quoted so
 * tokens containing shell metacharacters survive intact; cmd.exe gets nothing
 * (`export` does not exist there and `set` would leak across commands).
 */
export function buildAgentEnvAssignments(
  env: Record<string, string> | null | undefined,
  shell: string,
): string[] {
  if (!env || isCmdShell(shell)) return [];
  const entries = Object.entries(env).filter(
    ([name, value]) => AGENT_ENV_NAME_RE.test(name) && typeof value === "string" && value !== "",
  );
  if (entries.length === 0) return [];
  if (isPowerShellShell(shell)) {
    return entries.map(([name, value]) => `$env:${name} = ${quotePwshEnvValue(value)}`);
  }
  return entries.map(([name, value]) => `${name}=${quotePosixEnvValue(value)}`);
}

/**
 * Prefix an agent command with pager/editor-disabling env assignments, plus any
 * per-agent identity env (e.g. a GitHub App installation token).
 *
 * POSIX: `export …;` line — for multi-line commands it is prepended as its own
 * line so the command still goes through the temp-script path unchanged.
 * PowerShell: `$env:` assignments joined with `; `.
 * Only cmd.exe is left unchanged (`export` is not a thing there) — every other
 * non-PowerShell shell is treated as POSIX-flavored, since bash/zsh/fish all
 * accept the `export` form. The timeout rescue still applies to anything that
 * chokes on the prefix (see executeInTerminal).
 *
 * Only agent-invoked executions are prefixed. Human keystrokes into the same
 * terminal are untouched, so the user's own `git log` still pages normally.
 */
export function buildAgentCommand(
  command: string,
  shell: string,
  agentEnv?: Record<string, string> | null,
): string {
  if (isCmdShell(shell)) return command;
  const trimmed = command.trim();
  if (!trimmed) return command;

  const extra = buildAgentEnvAssignments(agentEnv, shell);

  if (isPowerShellShell(shell)) {
    const assignments = [...AGENT_TERMINAL_ENV_PWSH, ...extra];
    return `${assignments.join("; ")}; ${trimmed}`;
  }

  const exportPrefix = `export ${[...AGENT_TERMINAL_ENV_POSIX, ...extra].join(" ")};`;
  if (command.includes("\n")) {
    return `${exportPrefix}\n${command}`;
  }
  return `${exportPrefix} ${trimmed}`;
}

/**
 * Resolve extra command env for one agent tool call. Failure is never fatal:
 * an unreachable GitHub App (revoked installation, network error) must not
 * break the agent's shell, it just runs without the App identity.
 */
async function resolveAgentCommandEnv(
  resolver: AgentEnvResolver | undefined,
  context: ToolContext,
): Promise<Record<string, string> | undefined> {
  if (!resolver) return undefined;
  try {
    return (await resolver(context)) ?? undefined;
  } catch {
    return undefined;
  }
}

/**
 * Prepare a single-line command for a raw write() into a PTY.
 *
 * PSReadLine re-renders its whole input buffer every time it processes more
 * input. A long command written in one write() still reaches ConPTY/Win32
 * console input in several chunks, so the terminal stream ends up with one
 * echo frame per chunk — the command text appears duplicated (the card shows
 * `PS ...> <cmd prefix cut>…<cmd prefix cut>…` style concatenated frames).
 *
 * Wrapping the input in bracketed-paste markers (ESC[200~ … ESC[201~) makes
 * PSReadLine treat the whole command as one paste and render it in a single
 * frame. It only kicks in when the shell actually enabled bracketed paste
 * (CSI ?2004h at the prompt — see TerminalSurface/RemoteTerminalSurface
 * `bracketedPasteEnabled`), it only applies to PowerShell line-editing, and
 * multi-line input is left alone (the paste path is for one physical line).
 */
export function buildSingleLineTerminalInput(
  bracketedPasteEnabled: boolean,
  shell: string,
  text: string,
): string {
  if (!bracketedPasteEnabled) return text;
  if (text.includes("\n")) return text;
  if (!isPowerShellShell(shell)) return text;
  return `\x1b[200~${text}\x1b[201~`;
}

/**
 * Low-false-positive signals that a pager has stopped mid-command and is
 * waiting on the PTY. Unlike PAGER_PROMPT_PATTERNS (which scans the entire
 * output for cheap heuristics like any line ending in ":"), this only accepts
 * pager markers anchored at the END of the output tail, so healthy build/test
 * output cannot trigger it. Used by the pager watchdog to send `q` early
 * instead of letting the command eat the whole timeout.
 */
export function hasStrongPagerPrompt(raw: string): boolean {
  if (!raw) return false;
  const cleaned = stripAnsi(raw).replace(/\r/g, "");
  const tail = cleaned.slice(-600);
  // `(END)` is the archetypal "less is waiting" marker (with or without the
  // trailing cursor-positioned spaces some terminals add).
  if (/^\s*\(\s*END\s*\)\s*$/.test(tail.split("\n").pop() ?? "")) return true;
  // man(1) pager prompts.
  if (/\bpress\s+RETURN\b|\bNo\s+next\s+tag\b|\bUse\s+old\s+bottom\b/i.test(tail)) return true;
  // A lone ":" line at the very end — less's default prompt when no status
  // line is set. The $ anchor plus the lone-line requirement keeps output
  // like "Dependencies resolved:" from matching.
  if (/(?:^|\n)\s*:\s*$/.test(tail)) return true;
  return false;
}

/** Send remote PowerShell scripts as one input line, including on PSReadLine
 * versions that do not support bracketed paste. Dot-sourcing preserves cwd
 * and variables in the persistent terminal without a gateway-local file. */
export function buildRemoteTerminalInput(command: string, shell: string): string {
  if (isPowerShellShell(shell)) {
    const encoded = Buffer.from(command, "utf8").toString("base64");
    return `. ([scriptblock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('${encoded}'))))\r`;
  }
  return `\x1b[200~${command}\x1b[201~\r`;
}

export function buildTerminalExitMarkerCommand(shell: string, token: string): string {
  return isPowerShellShell(shell)
    ? `$jaitExitCode = if ($?) { 0 } elseif ($null -ne $LASTEXITCODE) { $LASTEXITCODE } else { 1 }; Write-Output "${token}:$jaitExitCode"`
    : `printf '\\n${token}:%s\\n' "$?"`;
}

function isSshCommand(command: string): boolean {
  return /^\s*ssh(?:\s|$)/.test(command);
}

function isSshSecretPrompt(command: string, prompt: string): boolean {
  return isSshCommand(command) && /(?:password|passphrase).*:\s*$/i.test(prompt);
}

/** Race a promise against an AbortSignal */
/** Workflow commands get Ctrl+C first, then this grace period before the terminal is stopped. */
const WORKFLOW_STOP_GRACE_MS = 2_000;

/**
 * Stop policy for a workflow command. `hardStop` tears the terminal down, which
 * is the only stop that reaches children that ignore Ctrl+C. It resolves `false`
 * when the terminal was already gone, so nothing can still be running.
 */
export interface WorkflowCommandStop {
  hardStop: () => Promise<boolean>;
  graceMs: number;
}

function raceAbort<T>(promise: Promise<T>, signal: AbortSignal): Promise<T> {
  if (signal.aborted) return Promise.reject(new Error("Cancelled"));
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(new Error("Cancelled"));
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (v) => { signal.removeEventListener("abort", onAbort); resolve(v); },
      (e) => { signal.removeEventListener("abort", onAbort); reject(e); },
    );
  });
}

/** Age at which leftover command scripts are swept (best effort). */
const COMMAND_SCRIPT_TTL_MS = 24 * 60 * 60_000;

/**
 * Write a multi-line command to a temp script for the shell to source.
 *
 * Sourcing keeps the command atomic: PSReadLine otherwise treats each \n as a
 * separate Enter keystroke, and every shell reports a separate exit code per
 * line — which the background-completion watcher would read as the whole
 * command having finished. Dot-sourcing runs in the current scope, so cwd and
 * variables still persist across calls.
 */
function writeCommandScript(command: string, projectRoot: string): string {
  const dir = join(projectRoot, ".jait", "artifacts", "jait-terminal");
  mkdirSync(dir, { recursive: true });

  // Background commands have no natural point at which to delete their script
  // (the shell reads it while running), so sweep old ones here instead.
  try {
    const cutoff = Date.now() - COMMAND_SCRIPT_TTL_MS;
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      try {
        if (statSync(path).mtimeMs < cutoff) unlinkSync(path);
      } catch { /* raced with another sweep */ }
    }
  } catch { /* sweeping is best effort */ }

  const file = join(dir, `cmd-${uuidv7()}.ps1`);
  writeFileSync(file, command, { encoding: "utf-8", mode: 0o600, flag: "wx" });
  return file;
}

// ── Session terminal management ──────────────────────────────────

/**
 * Get the session's existing terminal or spin up a new one.
 * Enforces the global MAX_TERMINALS limit — oldest terminal is
 * stopped when the cap is hit (the tool result will mention this).
 */
async function ensureSessionTerminal(
  registry: SurfaceRegistry,
  context: ToolContext,
  preferredId?: string,
  ws?: WsControlPlane,
  isBackground = false,
): Promise<{ surface: ManagedTerminalSurface; terminalId: string; isNew: boolean; warning?: string }> {
  const terminalKey = sessionTerminalKey(context);

  if (preferredId) {
    if (backgroundCommandMonitor.hasWatcherForTerminal(preferredId)) {
      throw new Error(
        `Requested terminal ${preferredId} is still running a watched background command. ` +
          "Wait for its automatic completion notification instead of sending another command to that terminal.",
      );
    }

    const existingSurface = registry.getSurface(preferredId);
    if (existingSurface?.type === "terminal" && existingSurface.state === "running") {
      (existingSurface as ManagedTerminalSurface).touch();
      return { surface: existingSurface as ManagedTerminalSurface, terminalId: preferredId, isNew: false };
    }

    const remoteNodeId = context.executionNodeId && context.executionNodeId !== "gateway"
      ? context.executionNodeId
      : null;
    if (!remoteNodeId) {
      throw new Error(`Requested terminal ${preferredId} is not running`);
    }
    if (!ws) {
      throw new Error("Remote terminal execution requires the WebSocket control plane");
    }

    const remoteSurface = new RemoteTerminalSurface(preferredId, ws, remoteNodeId, { reuseOnly: true });
    registry.registerInstance(preferredId, remoteSurface);
    if (context.userId) registry.setOwner(preferredId, context.userId);
    try {
      await remoteSurface.start({
        sessionId: context.sessionId,
        userId: context.userId,
        projectRoot: context.projectRoot,
        nodeId: remoteNodeId,
      });
      await remoteSurface.waitForPrompt();
      registry.onSurfaceStarted?.(preferredId, remoteSurface);
      sessionTerminalMap.set(terminalKey, preferredId);
      return { surface: remoteSurface, terminalId: preferredId, isNew: false };
    } catch (error) {
      registry.unregister(preferredId);
      const reason = error instanceof Error ? error.message : String(error);
      throw new Error(`Requested terminal ${preferredId} is unavailable: ${reason}`);
    }
  }

  // 2. Try the session's default terminal — but never for a background
  //    command. A background command (server/watcher) must run in its own
  //    terminal so the agent's next foreground command isn't typed into a
  //    busy shell (which would hang, then Ctrl+C the background process).
  if (!isBackground) {
    const existingId = sessionTerminalMap.get(terminalKey);
    if (existingId) {
      // A foreground wait may have expired and left this default terminal
      // running under the background monitor. Never write a new command into it.
      if (!backgroundCommandMonitor.hasWatcherForTerminal(existingId)) {
        try {
          const s = registry.getSurface(existingId);
          if (s && s.type === "terminal" && s.state === "running") {
            (s as ManagedTerminalSurface).touch();
            return { surface: s as ManagedTerminalSurface, terminalId: existingId, isNew: false };
          }
        } catch { /* gone */ }
      }
      sessionTerminalMap.delete(terminalKey);
    }
  }

  // 3. Enforce global limit — stop oldest terminal(s) if at cap
  let warning: string | undefined;
  const allTerminals = registry
    .listSurfaces()
    .filter((s) => s.type === "terminal" && s.state === "running");

  if (allTerminals.length >= MAX_TERMINALS) {
    // Never evict a terminal running a watched background command or an active
    // foreground command — killing it mid-execution produces spurious SIGHUP
    // (exit 129) failures and loses the command output.
    const evictable = allTerminals.filter(
      (s) => !backgroundCommandMonitor.hasWatcherForTerminal(s.id) && !managedTerminalExecutions.has(s.id),
    );
    const idleMsOf = (s: { idleMs?: unknown }): number => (typeof s.idleMs === "number" ? s.idleMs : 0);
    evictable.sort((a, b) => idleMsOf(b as { idleMs?: unknown }) - idleMsOf(a as { idleMs?: unknown }));
    const oldest = evictable[0];
    if (oldest) {
      await registry.stopSurface(oldest.id, "terminal limit reached");
      // Clean up stale session mapping
      for (const [sid, tid] of sessionTerminalMap.entries()) {
        if (tid === oldest.id) { sessionTerminalMap.delete(sid); break; }
      }
      warning = `Terminal limit (${MAX_TERMINALS}) reached — stopped least-recently-used idle terminal ${oldest.id}`;
    } else {
      warning = `Terminal limit (${MAX_TERMINALS}) reached, but every terminal is busy running a command — starting an extra terminal`;
    }
    console.log(`[terminal] ${warning}`);
  }

  // 4. Create a new terminal
  const terminalId = `term-${uuidv7()}`;
  let surface: ManagedTerminalSurface;
  const remoteNodeId = context.executionNodeId && context.executionNodeId !== "gateway"
    ? context.executionNodeId
    : null;
  if (remoteNodeId) {
    if (!ws) throw new Error("Remote terminal execution requires the WebSocket control plane");
    const remoteSurface = new RemoteTerminalSurface(terminalId, ws, remoteNodeId);
    registry.registerInstance(terminalId, remoteSurface);
    if (context.userId) registry.setOwner(terminalId, context.userId);
    try {
      await remoteSurface.start({
        sessionId: context.sessionId,
        userId: context.userId,
        projectRoot: context.projectRoot,
        nodeId: remoteNodeId,
      });
      registry.onSurfaceStarted?.(terminalId, remoteSurface);
      surface = remoteSurface;
    } catch (error) {
      registry.unregister(terminalId);
      throw error;
    }
  } else {
    surface = (await registry.startSurface("terminal", terminalId, {
      sessionId: context.sessionId,
        userId: context.userId,
      projectRoot: context.projectRoot,
    })) as TerminalSurface;
  }

  // Only a foreground command becomes the session's default terminal. A
  // background command keeps its own terminal so it never blocks the agent's
  // normal command terminal.
  if (!isBackground) {
    sessionTerminalMap.set(terminalKey, terminalId);
  }

  // Wait for shell integration to signal prompt-ready (OSC 633;B)
  await surface.waitForPrompt();

  return { surface, terminalId, isNew: true, warning };
}

// ── OSC 633 command execution ────────────────────────────────────

/**
 * Parse OSC 633 sequences from raw PTY data.
 *
 * The shell integration scripts emit:
 *   \x1b]633;C\x07       — command execution started
 *   \x1b]633;D;{exit}\x07 — command finished, exit code
 *   \x1b]633;B\x07       — prompt ready (after D)
 *
 * We listen for D (command done + exit code) to know the command
 * finished, and capture all output between C and D.
 */

// Regex for OSC 633;D;{exitCode} — terminated by BEL (\x07) or ST (\x1b\\)
// Exit code can be empty (null $LASTEXITCODE), a number, or negative
const OSC_DONE_RE = /\x1b\]633;D;(-?\d*)(?:\x07|\x1b\\)/;

// Regex for OSC 633;B — prompt end (command-line ready).
// B is always the LAST marker in the prompt sequence (D → P → A → prompt → B),
// but PowerShell's formatting pipeline can flush output *after* B arrives in
// the PTY.  We use a short settle timer after D+B to capture late output.
const OSC_PROMPT_END_RE = /\x1b\]633;B(?:\x07|\x1b\\)/;

/**
 * Send a command into a persistent terminal and capture its output + exit
 * code using OSC 633 shell integration sequences.
 *
 * The command is sent **unmodified** — no wrapping, no temp files, no
 * escaping.  The shell's prompt hook emits OSC 633;D with the exit code
 * when the command completes.
 *
 * Completion is gated on **both** D (exit code) and B (prompt-end), followed
 * by a short settle period.  B is the last marker in the prompt sequence, but
 * PowerShell's formatting pipeline can flush command output *after* D+B arrive.
 * A 50 ms settle timer captures this late output without arbitrary long waits.
 *
 * Multi-line commands are written to a temp .ps1 file and dot-sourced so
 * they execute atomically in the current scope — PSReadLine otherwise
 * treats each \n as a separate Enter keystroke, garbling execution order.
 */
export function executeInTerminal(
  surface: ManagedTerminalSurface,
  command: string,
  timeoutMs: number,
  shell: string,
  projectRoot: string,
  onChunk?: (chunk: string) => void,
  signal?: AbortSignal,
  requestInteractiveSecret?: (prompt: string, meta: { attempt: number; retry: boolean }) => Promise<string | null>,
  onWaitTimeout?: (state: { raw: string; completionToken?: string; cleanup: () => void }) => boolean,
  workflowStop?: WorkflowCommandStop,
): Promise<{ output: string; exitCode: number | null; timedOut: boolean; interactionRequired?: boolean; pagerEscaped?: boolean; outputFilter?: string | null }> {
  return new Promise((resolve) => {
    if (signal?.aborted) { resolve({ output: "Cancelled", exitCode: null, timedOut: false }); return; }
    let raw = "";
    let settled = false;
    let promptRequestInFlight = false;
    // Secret prompts can re-appear after a rejected answer (sudo's "Sorry,
    // try again.", OpenSSH's "Permission denied, please try again."). Only
    // output received after the last detected prompt is scanned for the next
    // one, and attempts are bounded by MAX_SECRET_ATTEMPTS, so a mistyped
    // password is retried instead of hanging until the timeout.
    let promptScanOffset = 0;
    let secretAttempts = 0;
    // VS Code parity: when the remote shell has OSC 633 integration (a B
    // prompt-end marker was observed), completion is detected via D+B exactly
    // like local terminals — no sentinel command is appended, so no odd
    // sentinel line lands in the terminal scrollback. The sentinel is only a
    // fallback for remote shells without integration.
    const remoteCompletionToken = surface instanceof RemoteTerminalSurface
      && !surface.shellIntegrationReady
      ? `__JAIT_REMOTE_DONE_${uuidv7()}__`
      : null;

    // Cached D-marker result so we only scan for it once
    let dMatch: { exitCode: number; end: number } | null = null;

    // Settle timer: after D+B is detected, wait briefly for any late
    // output from PowerShell's deferred formatting pipeline before
    // calling finish().  Each new PTY chunk resets the timer.
    let settleTimer: ReturnType<typeof setTimeout> | null = null;
    let settleExitCode: number | null = null;

    let timer: ReturnType<typeof setTimeout> | null = null;
    // Workflow commands: the process deadline was reached (reported as timedOut), and the pending hard stop.
    let deadlineReached = false;
    let hardStopTimer: ReturnType<typeof setTimeout> | null = null;

    // Pager watchdog: pagers block waiting on the PTY, so a wedged command
    // would otherwise sit until the full timeout and then get Ctrl+C — which
    // `less`/`man` swallow (or turn into a repaint), leaving the terminal
    // captured. Instead, once ≥10s has elapsed, probe the output every 5s:
    // when a strong pager prompt is visible, send `q` (+ Enter for man's
    // "press RETURN" case) and give the command a fresh 2.5s to finish. An
    // occasional `q` typed into a shell prompt (no pager) is harmless — it
    // just echoes or starts an incremental search that immediately ends.
    let pagerEscaped = false;
    // Set when a command-aware output filter rewrote the captured text (see
    // command-output-filters.ts).  Surfaced on the tool result as provenance.
    let outputFilterNote: string | null = null;
    let watchdogTimer: ReturnType<typeof setInterval> | null = null;
    const stopPagerWatchdog = () => {
      if (watchdogTimer) {
        clearInterval(watchdogTimer);
        watchdogTimer = null;
      }
    };
    const watchdogStartupTimer = setTimeout(() => {
      if (settled || timeoutMs <= 0) return;
      watchdogTimer = setInterval(() => {
        if (settled) {
          stopPagerWatchdog();
          return;
        }
        if (hasStrongPagerPrompt(raw)) {
          pagerEscaped = true;
          surface.write("q");
          setTimeout(() => {
            if (!settled) { try { surface.write("\r"); } catch { /* terminal gone */ } }
          }, 120);
          if (timer) clearTimeout(timer);
          timer = setTimeout(() => finish(true), 2500);
        }
      }, 5000);
    }, 10_000);

    // Workflow stop: Ctrl+C first, then the hard stop after the grace period.
    // Settling waits for the terminal's exit (or proof it was already gone), so
    // the caller never releases its worker while the command may still run.
    const scheduleHardStop = (stop: WorkflowCommandStop) => {
      if (settled || hardStopTimer) return;
      hardStopTimer = setTimeout(() => {
        hardStopTimer = null;
        if (settled) return;
        void stop.hardStop().then((stopped) => {
          if (!stopped) finish(deadlineReached, null);
        }, () => undefined);
      }, stop.graceMs);
    };

    const armTimer = () => {
      if (timeoutMs <= 0 || settled) return;
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        if (workflowStop) {
          // A workflow command has no background hand-off: its deadline is the process deadline.
          deadlineReached = true;
          try { surface.write("\x03"); } catch { /* terminal already gone */ }
          scheduleHardStop(workflowStop);
          return;
        }
        // A wait deadline is not a process deadline: hand the live execution
        // to the background monitor before releasing this listener.
        const scriptToClean = tmpFile;
        if (onWaitTimeout?.({
          raw,
          completionToken: remoteCompletionToken ?? undefined,
          cleanup: () => { if (scriptToClean) { try { unlinkSync(scriptToClean); } catch { /* gone */ } } },
        })) {
          tmpFile = null; // the watcher now owns script cleanup
          finish(true);
          return;
        }
        // If no watcher can own it, preserve the bounded execution fallback.
        surface.write("\x03\r");
        setTimeout(() => finish(true), 500);
      }, timeoutMs);
    };

    const listener = (data: string) => {
      raw += data;

      // Stream cleaned output to the frontend (strip OSC 633 / ANSI / BEL
      // to avoid system beeps and rendering issues in the browser)
      if (onChunk) {
        const clean = cleanChunk(data);
        if (clean) onChunk(clean);
      }

      if (settled) return;

      if (requestInteractiveSecret && !promptRequestInFlight && secretAttempts < MAX_SECRET_ATTEMPTS) {
        const fresh = raw.slice(promptScanOffset);
        const prompt = getInteractivePromptLabel(fresh);
        if (prompt) {
          promptRequestInFlight = true;
          promptScanOffset = raw.length;
          secretAttempts += 1;
          const attempt = secretAttempts;
          const retry = attempt > 1 && SECRET_RETRY_HINT_PATTERNS.some((pattern) => pattern.test(fresh));
          if (timer) clearTimeout(timer);
          void requestInteractiveSecret(prompt, { attempt, retry }).then((secret) => {
            if (settled) return;
            promptRequestInFlight = false;
            if (!secret) {
              surface.write("\x03\r");
              setTimeout(() => finish(false, null), 500);
              return;
            }
            surface.write(`${secret}\r`);
            armTimer();
          });
          return;
        }
      }

      if (remoteCompletionToken) {
        const completionMatch = raw.match(new RegExp(`${remoteCompletionToken}:(-?\\d+)`));
        if (completionMatch) {
          settleExitCode = parseInt(completionMatch[1]!, 10);
          settleTimer = setTimeout(() => finish(false, settleExitCode), 50);
          return;
        }
      }

      // If we're in the settling phase (D+B already detected), reset
      // the timer — more data just arrived that we want to capture.
      if (settleTimer) {
        clearTimeout(settleTimer);
        settleTimer = setTimeout(() => finish(false, settleExitCode), 50);
        return;
      }

      // Step 1: Find D marker (command done — provides exit code)
      if (!dMatch) {
        const m = raw.match(OSC_DONE_RE);
        if (m) {
          dMatch = {
            exitCode: m[1] ? parseInt(m[1], 10) : 0,
            end: m.index! + m[0].length,
          };
        }
      }

      // Step 2: After D, wait for B (prompt-end).  Don't finish
      // immediately — PowerShell can flush command output *after* the
      // prompt markers.  Start a settle timer: if no more data arrives
      // within 50 ms the output is considered complete.
      if (dMatch && OSC_PROMPT_END_RE.test(raw.slice(dMatch.end))) {
        settleExitCode = dMatch.exitCode;
        settleTimer = setTimeout(() => finish(false, settleExitCode), 50);
        return;
      }

      // Some sessions have a working interactive shell but no OSC 633
      // completion markers.  A returned prompt is still enough to know a
      // simple command has finished, so fall back to prompt detection.
      // Workflow commands never take this path: a prompt-looking line can be an echo, and an inferred
      // exit code would let a gate pass while the command still runs. They finish on D+B, exit or stop.
      if (!workflowStop && !dMatch && hasShellPrompt(raw, shell)) {
        settleExitCode = inferFallbackExitCode(raw);
        settleTimer = setTimeout(() => finish(false, settleExitCode), 100);
      }
    };

    const finish = (timedOut: boolean, exitCode: number | null = null, interactionRequired = false) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      clearTimeout(watchdogStartupTimer);
      stopPagerWatchdog();
      if (settleTimer) clearTimeout(settleTimer);
      if (hardStopTimer) clearTimeout(hardStopTimer);
      signal?.removeEventListener("abort", onAbort);
      surface.removeOutputListener(listener);
      surface.removeExitListener?.(exitListener);

      // Clean up temp script file
      if (tmpFile) {
        try { unlinkSync(tmpFile); } catch { /* already gone */ }
      }

      // Strip all OSC 633 sequences (A, B, C, D, E, P) — they are invisible
      // control codes, so removing them leaves only visible text in order:
      //   echoed command → command output → prompt text
      let output = raw.replace(/\x1b\]633;[A-Z][^\x07]*(?:\x07|\x1b\\)/g, "");

      // Strip ANSI and clean up
      output = stripAnsi(output).replace(/\r/g, "");

      // Split into lines for targeted cleanup
      const lines = output
        .split("\n")
        .filter((line) => !remoteCompletionToken || !line.includes(remoteCompletionToken));

      // Remove the echoed command.  For single-line commands PSReadLine
      // echoes the command text.  For multi-line (dot-sourced via temp
      // file) it echoes the `. 'path'` invocation instead.
      if (tmpFile) {
        // Remove the dot-source line echo
        if (lines.length > 0 && lines[0]!.includes(tmpFile.replace(/\\/g, "\\\\"))) {
          lines.shift();
        } else if (lines.length > 0 && (lines[0]!.trim().startsWith(". '") || lines[0]!.trim().startsWith("."))) {
          lines.shift();
        }
      } else {
        const cmdLines = command.trim().split("\n").map((l) => l.trim());
        while (lines.length > 0 && cmdLines.length > 0) {
          const head = lines[0]!.trim();
          const cmdHead = cmdLines[0]!;
          if (head === cmdHead || head.endsWith(cmdHead) || cmdHead.startsWith(head)) {
            lines.shift();
            cmdLines.shift();
          } else {
            break;
          }
        }
      }

      // Remove trailing empty lines
      while (lines.length > 0 && lines[lines.length - 1]!.trim() === "") {
        lines.pop();
      }

      // Remove the prompt line at the end (e.g. "PS E:\path> ")
      for (let i = lines.length - 1; i >= 0; i--) {
        const line = lines[i]!.trim();
        if (isShellPromptLine(line, shell)) {
          lines.splice(i, 1);
        }
      }

      // Command-aware compression runs *before* the generic bounding step so a
      // recognized command (git/ls/grep/tests) can replace its verbose output
      // with a faithful summary that still keeps failures.  Anything it cannot
      // safely shrink falls through unchanged to the bounding path below.
      let body = lines.join("\n").trim();
      const filtered = commandOutputFilteringEnabled()
        ? compressCommandOutput(command, body)
        : null;
      if (filtered) {
        body = filtered.output;
        outputFilterNote = filtered.note;
      }

      output = truncateTerminalToolOutput(body);

      resolve({ output: output || "(no output)", exitCode, timedOut: timedOut || deadlineReached, interactionRequired, pagerEscaped, outputFilter: outputFilterNote });
    };

    // Actual shell exit is authoritative even when no prompt/OSC marker follows.
    // A workflow command is judged by its own done marker. A shell that dies before that marker was
    // killed or stopped mid-command, so its exit status says nothing about the command and cannot pass a gate.
    const exitListener = (exitCode: number | null) => {
      if (settled) return;
      settleExitCode = workflowStop ? (dMatch?.exitCode ?? (exitCode === 0 ? null : exitCode)) : exitCode;
      if (settleTimer) clearTimeout(settleTimer);
      settleTimer = setTimeout(() => finish(false, settleExitCode), 50);
    };
    // Listen BEFORE writing so we don't miss fast output.
    surface.addOutputListener(listener);
    surface.addExitListener?.(exitListener);

    const onAbort = () => {
      surface.write("\x03");
      // A workflow command settles only once its terminal has exited (see scheduleHardStop).
      if (workflowStop) { scheduleHardStop(workflowStop); return; }
      setTimeout(() => finish(false, null), 500);
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    armTimer();

    // For multi-line commands, write to a temp .ps1 file and dot-source it.
    // PSReadLine treats each \n as a separate Enter keystroke — bracketed
    // paste mode is unreliable across PSReadLine versions.  Dot-sourcing
    // runs the script in the current scope (variables persist) and
    // guarantees atomic execution.  Cleanup happens in finish().
    let tmpFile: string | null = null;
    if (surface instanceof RemoteTerminalSurface && remoteCompletionToken) {
      const terminalInput = [
        command,
        buildTerminalExitMarkerCommand(shell, remoteCompletionToken),
      ].join("\n");
      surface.write(buildRemoteTerminalInput(terminalInput, shell));
    } else if (command.includes("\n")) {
      tmpFile = writeCommandScript(command, projectRoot);
      surface.write(`. '${tmpFile.replace(/'/g, "''")}'\r`);
    } else {
      // Single line: wrap in bracketed paste when the shell's line editor
      // supports it so PSReadLine echoes the command in exactly one frame
      // (see buildSingleLineTerminalInput).
      surface.write(
        buildSingleLineTerminalInput(surface.bracketedPasteEnabled, shell, command) + "\r",
      );
    }
  });
}

// ── Tool definitions ─────────────────────────────────────────────

export interface TerminalSshTarget {
  host: string;
  username: string;
  port?: number;
  authMethod?: "password" | "key";
  strictHostKeyChecking?: boolean;
  sudoUser?: string;
}

export interface TerminalSshDependencies {
  userSecrets?: UserSecretService;
  ptyFactory?: SshPtyFactory;
  /** Test seam; production uses the same executor as legacy ssh.run calls. */
  run?: (input: SshRunInput, context: ToolContext) => Promise<ToolResult>;
}

export const sshTargetParameter: ToolPropertySchema = {
  type: "object",
  description: "Run on a remote Linux host over SSH in the foreground. elevated:true uses remote sudo. Cannot be combined with nodeId, sandbox, terminalId, isBackground, or yieldTimeMs.",
  properties: {
    host: { type: "string", description: "Remote host or IP address" },
    username: { type: "string", description: "Remote SSH username" },
    port: { type: "number", description: "SSH port, default 22" },
    authMethod: { type: "string", enum: ["password", "key"], description: "Authentication method. Defaults to key. Password uses a user-only secret prompt." },
    strictHostKeyChecking: { type: "boolean", description: "Whether OpenSSH should enforce known_hosts checking, default true" },
    sudoUser: { type: "string", description: "Optional target user for remote sudo (sudo -u). Defaults to root." },
  },
  required: ["host", "username"],
};

interface TerminalRunInput {
  command: string;
  sessionId?: string;
  terminalId?: string;
  timeout?: number;
  yieldTimeMs?: number;
  isBackground?: boolean;
  sandbox?: boolean;
  sandboxMountMode?: SandboxMountMode;
  /** Run on another connected device instead of the project's machine. */
  nodeId?: string;
  /** Run on a remote Linux host over SSH instead of a local/device terminal. */
  ssh?: TerminalSshTarget;
  /** Run with elevated privileges (sudo on POSIX, UAC or credentials on Windows). */
  elevated?: boolean;
  /** Windows only: administrator account for credential-based elevation. */
  username?: string;
  /** Short human-readable reason shown in the password prompt. */
  reason?: string;
}

interface TerminalStreamInput {
  sessionId: string;
  projectRoot?: string;
  cols?: number;
  rows?: number;
}

/**
 * Resolves extra environment for an agent-invoked command from the tool
 * context — used to give a persona agent its own GitHub App identity
 * (installation token + bot git identity) instead of the operator's personal
 * token. Returning null/undefined means "run with no extra identity".
 */
export type AgentEnvResolver = (
  context: ToolContext,
) => Promise<Record<string, string> | null | undefined> | Record<string, string> | null | undefined;

function shellSingleQuote(value: string): string {
  return `'${value.replace(/'/g, `'\\''`)}'`;
}

/**
 * POSIX elevation runs `sudo` inside the visible PTY, so the existing
 * interactive-prompt detection collects the password through the secret prompt
 * (never the LLM). `-k` forces a fresh password each time, like `sudo -S` did.
 */
function buildSudoCommand(command: string): string {
  return `sudo -k -p '[sudo] password for %p: ' -- sh -lc ${shellSingleQuote(command)}`;
}

function elevatedPasswordPrompt(reason: string | undefined, prompt: string, retry = false): string {
  const trimmed = reason?.trim();
  const base = trimmed ? `Password to run an elevated command: ${trimmed}` : prompt;
  return retry ? `That password was not accepted — try again. ${base}` : base;
}

/** Windows credential errors that mean the password itself was rejected. */
const WINDOWS_LOGON_FAILURE_PATTERN =
  /user name or password is incorrect|logon failure|unknown user name or bad password/i;

/** Windows cannot elevate a persistent PTY shell, so it uses a one-shot UAC/credential wrapper. */
async function runElevatedOnWindows(
  input: TerminalRunInput,
  context: ToolContext,
  secretInput: SecretInputService | undefined,
  timeoutMs: number,
): Promise<ToolResult> {
  const command = input.command.trim();
  const username = input.username?.trim() || undefined;
  const cwd = context.projectRoot;
  // Without a username the native UAC dialog collects (and retries) the
  // credentials itself. With a username the password comes from the secret
  // prompt, so a rejected password is re-asked here, bounded like sudo.
  let password: string | null = null;
  for (let attempt = 1; attempt <= MAX_SECRET_ATTEMPTS; attempt += 1) {
    if (username) {
      if (!secretInput) return { ok: false, message: "Secret input service is unavailable" };
      const reason = input.reason?.trim();
      const base = reason
        ? `Password for ${username} to run an elevated command: ${reason}`
        : `Password for ${username} to run an elevated command`;
      password = await secretInput.requestSecret({
        sessionId: context.sessionId,
        userId: context.userId,
        title: "Administrator password",
        prompt: attempt > 1 ? `That password was not accepted — try again. ${base}` : base,
        requestedBy: "terminal.run",
        command,
        timeoutMs: 120_000,
      });
      if (!password) return { ok: false, message: "Administrator password was not provided" };
    }
    const result = await runWindowsElevatedCommand({ command, cwd, timeoutMs, username, password }, context);
    const output = [result.stdout, result.stderr].filter(Boolean).join("\n");
    const logonFailed = Boolean(username) && WINDOWS_LOGON_FAILURE_PATTERN.test(output);
    if (!logonFailed || attempt === MAX_SECRET_ATTEMPTS) {
      return {
        ok: !result.timedOut && result.exitCode === 0,
        message: result.timedOut
          ? `Elevated command timed out after ${timeoutMs}ms`
          : logonFailed
            ? "Elevated command failed: the administrator password was not accepted"
            : `Elevated command exited with code ${result.exitCode ?? "unknown"}`,
        data: {
          output: output || "(no output)",
          stdout: result.stdout,
          stderr: result.stderr,
          exitCode: result.exitCode,
          signal: result.signal,
          timedOut: result.timedOut,
          cwd,
          elevated: true,
        },
      };
    }
  }
  return { ok: false, message: "Administrator password was not provided" };
}

export type DefaultSandboxResolver = (userId?: string) => boolean;

const DEFAULT_SANDBOX_MEMORY_MB = 4096;
const DEFAULT_SANDBOX_CPU_LIMIT = "2.0";

function resolveSandboxMemoryLimitMb(): number {
  const parsed = Number.parseInt(process.env["JAIT_SANDBOX_MEMORY_MB"] ?? "", 10);
  return Number.isFinite(parsed) && parsed >= 256 ? parsed : DEFAULT_SANDBOX_MEMORY_MB;
}

function resolveSandboxCpuLimit(): string {
  const configured = process.env["JAIT_SANDBOX_CPU_LIMIT"]?.trim();
  return configured && /^\d+(?:\.\d+)?$/.test(configured) ? configured : DEFAULT_SANDBOX_CPU_LIMIT;
}

export function createTerminalRunTool(
  registry: SurfaceRegistry,
  sandboxManager = new SandboxManager(),
  ws?: WsControlPlane,
  secretInput?: SecretInputService,
  resolveAgentEnv?: AgentEnvResolver,
  resolveDefaultSandbox?: DefaultSandboxResolver,
  sshDeps: TerminalSshDependencies = {},
): ToolDefinition<TerminalRunInput> {
  return {
    name: "terminal.run",
    displayName: "Terminal",
    description:
      "Execute a shell command in a persistent terminal (visible to the user) and return the output. " +
      "The terminal stays alive between calls — like VS Code's integrated terminal. " +
      "Multi-line scripts, pipes, and complex syntax all work unchanged. " +
      "Returns completed output or, after a short initial wait, partial output and a tracked execution ID. Long commands continue with automatic completion notification. Use terminal.execution to inspect or cancel. " +
      "Agent commands are automatically prefixed with pager/editor-disabling variables (PAGER=cat, LESS=-FRX, GIT_EDITOR=true, GIT_MERGE_AUTOEDIT=no, …), so pagers and editors never capture the terminal; " +
      "if a pager still appears (e.g. `less -S` typed explicitly), it is detected and dismissed with `q` automatically without affecting the user's own keystrokes. " +
      "Set nodeId to run the command on another connected device (for example a Windows PC) instead of the machine that hosts the project; the command then runs with that device's working directory. " +
      "nodeId \"gateway\" forces execution on the gateway itself. Only terminal and filesystem tools accept a nodeId target. " +
      "Set ssh to run on a remote Linux host over SSH in the foreground; elevated:true then uses remote sudo. ssh cannot be combined with nodeId, sandbox, terminalId, isBackground, or yieldTimeMs. " +
      "Set elevated:true to run the command with administrator privileges (sudo on Linux/macOS, UAC on Windows, or credentials when username is given); this always asks the user for approval. " +
      "Passwords are collected through a user-only secret prompt and are never sent to the LLM or included in tool arguments.",
    tier: "standard",
    category: "terminal",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        command: { type: "string", description: "The shell command to execute" },
        nodeId: { type: "string", description: "Run on this connected device instead of the project's machine (e.g. a Windows PC). Use computer.targets to discover device ids; \"gateway\" forces the gateway itself." },
        ssh: sshTargetParameter,
        terminalId: { type: "string", description: "Reuse a specific terminal (omit to auto-select or create)" },
        timeout: { type: "number", description: "Execution deadline in ms: default 3600000, maximum 86400000. Expiry stops the execution. This is separate from yieldTimeMs; 0 or negative uses the default." },
        yieldTimeMs: { type: "number", description: "Initial wait in ms before returning a running execution: default 10000, maximum 30000. Zero yields immediately. The process continues until completion, cancellation, or timeout." },
        isBackground: { type: "boolean", description: "If true, return after startup output settles (up to 5 seconds). Useful for servers and watchers. Finite commands also yield automatically after yieldTimeMs. Completion resumes the agent automatically; inspect progress or cancel with terminal.execution." },
        sandbox: { type: "boolean", description: "Run inside Docker sandbox container" },
        sandboxMountMode: { type: "string", description: "Sandbox mount mode: none, read-only, read-write" },
        elevated: { type: "boolean", description: "Run with elevated (administrator) privileges. Linux/macOS use sudo in the terminal and prompt the user for the password; Windows shows UAC. Always requires user approval." },
        username: { type: "string", description: "Windows only, with elevated:true: administrator account username. When omitted on Windows, the native UAC dialog is shown instead." },
        reason: { type: "string", description: "With elevated:true: short human-readable reason shown in the password prompt." },
      },
      required: ["command"],
    },
    async execute(input: TerminalRunInput, context: ToolContext): Promise<ToolResult> {
      if (input.ssh) {
        if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
        if (input.nodeId !== undefined) {
          return { ok: false, message: "ssh cannot be combined with nodeId; choose one execution target" };
        }
        if (input.sandbox) {
          return { ok: false, message: "ssh cannot be combined with sandbox" };
        }
        if (input.terminalId !== undefined || input.isBackground || input.yieldTimeMs !== undefined) {
          return {
            ok: false,
            message: "SSH targets currently support foreground execution only; omit terminalId, isBackground, and yieldTimeMs",
          };
        }
        if (input.username !== undefined) {
          return { ok: false, message: "Use ssh.username for SSH; top-level username is only for Windows elevation" };
        }
        if (!input.command?.trim()) return { ok: false, message: "command is required" };
        const runSsh: NonNullable<TerminalSshDependencies["run"]> = sshDeps.run ?? ((sshInput, sshContext) =>
          createSshRunTool(secretInput, sshDeps.ptyFactory, sshDeps.userSecrets, "terminal.run")
            .execute(sshInput, sshContext));
        const sshContext = {
          ...context,
          executionNodeId: undefined,
          projectRoot: existsSync(context.projectRoot) ? context.projectRoot : process.cwd(),
        };
        return runSsh({
          host: input.ssh.host,
          username: input.ssh.username,
          command: input.command,
          port: input.ssh.port,
          timeoutMs: input.timeout === undefined ? 30_000 : resolveCommandTimeoutMs(input.timeout),
          authMethod: input.ssh.authMethod,
          strictHostKeyChecking: input.ssh.strictHostKeyChecking,
          sudo: input.elevated,
          sudoUser: input.ssh.sudoUser,
          reason: input.reason,
        }, sshContext);
      }

      // Every tool wait has a finite budget; live PTY commands can outlive it.
      // Agents may lift the 1-hour default up to a 24-hour cap, but
      // timeout: 0 / negative / non-numeric never disable the guard.
      const { terminalId: preferredId, isBackground } = input;
      const timeout = resolveCommandTimeoutMs(input.timeout);
      const yieldTimeMs = resolveCommandYieldMs(input.yieldTimeMs, timeout);
      // Workflow commands (gates) run in the foreground to completion or deadline: a yielded
      // command would be reported as ok while it still runs, and its stop would not be confirmed.
      // Goal checks are gateway-run gates too: they must settle before a verdict.
      const workflowRun = context.requestedBy === "workflow" || context.requestedBy === "loop.check";
      let command = input.command;

      if (input.elevated) {
        if (input.sandbox) return { ok: false, message: "elevated cannot be combined with sandbox" };
        if (!command?.trim()) return { ok: false, message: "command is required" };
        if (platform() === "win32") return runElevatedOnWindows(input, context, secretInput, timeout);
        const alreadyRoot = typeof process.getuid === "function" && process.getuid() === 0;
        if (!alreadyRoot) {
          if (!secretInput) return { ok: false, message: "Secret input service is unavailable" };
          command = buildSudoCommand(command);
        }
      }

      const useSandbox = input.sandbox !== undefined
        ? Boolean(input.sandbox)
        : !input.elevated
          && (!context.executionNodeId || context.executionNodeId === "gateway")
          && Boolean(context.sandboxContainerName || resolveDefaultSandbox?.(context.userId));

      if (useSandbox) {
        const sandboxCommand = rewriteProjectPathForSandboxCommand(command, context.projectRoot);
        return runSandboxBackgroundTerminal(sandboxManager, context.sandboxContainerName
          ? { containerName: context.sandboxContainerName, command: sandboxCommand, timeoutMs: timeout }
          : { command: sandboxCommand, projectRoot: context.projectRoot, timeoutMs: timeout,
              mountMode: input.sandboxMountMode ?? "read-write", networkEnabled: true,
              memoryLimitMb: resolveSandboxMemoryLimitMb(), cpuLimit: resolveSandboxCpuLimit() }, command, context,
          { isBackground: Boolean(isBackground), yieldTimeMs });
      }

      if (context.signal?.aborted) {
        return { ok: false, message: "Cancelled" };
      }

      try {
        // 1. Get or create a persistent terminal
        const { surface, terminalId, isNew, warning } =
          await ensureSessionTerminal(registry, context, preferredId, ws, isBackground);
        if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
        const outputOffset = getTerminalOutputOffset(surface);
        if (!(surface instanceof RemoteTerminalSurface)) {
          const error = commandSyntaxError(command, String(surface.snapshot().metadata?.shell ?? ""));
          if (error) return { ok: false, message: error, data: { terminalId, exitCode: null, syntaxError: true } };
        }
        const stopExecution = () => { void registry.stopSurface(terminalId).catch(() => {}); };

        // 2. Background mode: collect startup output, then keep watching
        //    the terminal for completion (OSC 633) so the agent can be
        //    automatically re-triggered when the command finishes.
        if (isBackground) {
          // Like Copilot async mode, keep the tool pending through startup.
          // An idle snapshot releases the tool, but is never called "ready".
          clearTerminalWaits(context.sessionId);
          let startupPending = true;
          let startupCancelled = false;
          let scriptFile: string | null = null;
          let startupOutput = "(no output)";
          let startupCompletion: { exitCode: number | null; output: string; timedOut?: boolean } | undefined;
          let idleTimer: ReturnType<typeof setTimeout> | undefined;
          let releaseStartup!: () => void;
          const startup = new Promise<void>((resolve) => { releaseStartup = resolve; });
          const startupTimer = setTimeout(releaseStartup, 5000);
          const onStartupAbort = () => {
            startupCancelled = true;
            try { surface.write("\x03"); } catch { /* terminal already gone */ }
            releaseStartup();
          };
          context.signal?.addEventListener("abort", onStartupAbort, { once: true });
          // Same rule as foreground execution: only inject the sentinel when
          // the shell has no OSC 633 integration (its B marker has never been
          // seen). With integration the monitor settles on 633;D directly —
          // no sentinel line echoed into the terminal scrollback.
          const completionToken = surface.shellIntegrationReady
            ? undefined
            : `__JAIT_BACKGROUND_DONE_${uuidv7()}__`;
          const watched = backgroundCommandMonitor.track({
            sessionId: context.sessionId,
            executionId: context.actionId,
            terminalId,
            command,
            surface,
            maxWatchMs: timeout,
            onCancel: stopExecution,
            onTimeout: stopExecution,
            completionToken,
            shell: String(surface.snapshot().metadata?.shell ?? ""),
            shouldNotify: () => !startupPending && !startupCancelled,
            onOutput: (raw) => {
              if (!startupPending) return;
              startupOutput = extractCompletionOutput(raw, command, String(surface.snapshot().metadata?.shell ?? ""));
              if (idleTimer) clearTimeout(idleTimer);
              idleTimer = setTimeout(releaseStartup, 500);
            },
            onComplete: ({ exitCode, output, timedOut }) => {
              sessionWaits.clear(backgroundWaitKey(terminalId));
              if (startupPending) {
                startupCompletion = { exitCode, output, timedOut };
                releaseStartup();
              }
              completeManagedTerminalExecution(
                terminalId,
                context.actionId,
                getTerminalCommandDoneEndOffset(surface, outputOffset)
                  ?? getTerminalOutputOffset(surface),
                output,
                context,
                ws,
              );
            },
            onStop: () => {
              sessionWaits.clear(backgroundWaitKey(terminalId));
              if (scriptFile) { try { unlinkSync(scriptFile); } catch { /* already gone */ } }
              clearManagedTerminalExecution(terminalId, context.actionId, context, ws);
            },
          });
          if (!watched) {
            clearTimeout(startupTimer);
            context.signal?.removeEventListener("abort", onStartupAbort);
            return { ok: false, message: "Background command limit reached; command was not started." };
          }
          setManagedTerminalExecution(terminalId, context, command, outputOffset, true, watched, ws);
          sessionWaits.raise({
            key: backgroundWaitKey(terminalId),
            kind: "background",
            sessionId: context.sessionId,
            label: "Background command running",
            detail: watched ? `Watching terminal ${terminalId} for completion` : terminalId,
          });
          // Multi-line commands must reach the shell as a *single* command.
          // Written raw, each line completes separately and the completion
          // marker for line 1 was mistaken for the whole command finishing —
          // so the agent got a "done" notification seconds in, and the real
          // completion was never reported. Sourcing a temp file runs the
          // whole thing in the current shell (cwd and variables persist) and
          // produces exactly one completion marker.
          const shell = String(surface.snapshot().metadata?.shell ?? "");
          // Same pager/editor hardening as foreground commands — background
          // commands must also never sit in a pager waiting on the PTY.
          const agentCommand = buildAgentCommand(
            command,
            shell,
            await resolveAgentCommandEnv(resolveAgentEnv, context),
          );
          if (context.signal?.aborted) {
            clearTimeout(startupTimer);
            context.signal.removeEventListener("abort", onStartupAbort);
            backgroundCommandMonitor.cancelExecution(context.sessionId, terminalId, context.actionId);
            return { ok: false, message: "Cancelled" };
          }
          scriptFile = command.includes("\n") && !(surface instanceof RemoteTerminalSurface)
            ? writeCommandScript(agentCommand, context.projectRoot)
            : null;
          const commandLine = scriptFile
            ? `. '${scriptFile.replace(/'/g, "''")}'`
            : agentCommand;
          const terminalInput = completionToken
            ? [commandLine, buildTerminalExitMarkerCommand(shell, completionToken)].join("\n")
            : commandLine;
          if (surface instanceof RemoteTerminalSurface) {
            surface.write(buildRemoteTerminalInput(terminalInput, shell));
          } else if (terminalInput.includes("\n")) {
            surface.write(`${terminalInput}\r`);
          } else {
            // Single line: wrap in bracketed paste when the shell's line
            // editor supports it so PSReadLine echoes the command in exactly
            // one frame (see buildSingleLineTerminalInput).
            surface.write(
              buildSingleLineTerminalInput(surface.bracketedPasteEnabled, shell, terminalInput) + "\r",
            );
          }
          try {
            await startup;
          } finally {
            clearTimeout(startupTimer);
            if (idleTimer) clearTimeout(idleTimer);
            context.signal?.removeEventListener("abort", onStartupAbort);
            startupPending = false;
          }
          if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
          if (startupCompletion) {
            return {
              ok: startupCompletion.exitCode === 0,
              message: startupCompletion.timedOut ? "Command timed out (execution stopped)" : `Command completed (exit code ${startupCompletion.exitCode ?? "unavailable"})`,
              data: { ...startupCompletion, terminalId, executionId: context.actionId, outputOffset,
                outputEndOffset: getTerminalOutputOffset(surface), timedOut: startupCompletion.timedOut ?? false, isBackground: false, watched: false },
            };
          }
          if (watched) backgroundCommandMonitor.announceYield(context.sessionId, context.actionId);
          return {
            ok: true,
            message: watched
              ? `Command is running in terminal ${terminalId}. Output below is a startup snapshot, not completion. Check for independent work now and keep going if any remains. If every next step depends on this result, end your turn and completion will resume you automatically. Do not poll or rerun the command.`
              : `Command is running in terminal ${terminalId}, but could not be watched. No automatic completion notification will be sent.`,
            data: {
              output: startupOutput,
              exitCode: null,
              timedOut: false,
              terminalId,
              executionId: context.actionId,
              outputOffset,
              isBackground: true,
              watched,
            },
          };
        }

        // 3. Execute the command (sentinel-based)
        clearTerminalWaits(context.sessionId);
        setManagedTerminalExecution(terminalId, context, command, outputOffset, false, null, ws);
        let result: Awaited<ReturnType<typeof executeInTerminal>>;
        let outputEndOffset: number | null = null;
        let movedToBackground = false;
        const startedAt = Date.now();
        try {
          // Pager/editor hardening: agent commands run in a real PTY, so
          // `git log`, `man …`, `git commit`, rebase, etc. would otherwise
          // open a pager/editor and hold the pipe hostage until the timeout.
          // Prefixing makes them behave like a non-interactive pipe. Human
          // keystrokes in the same terminal are unaffected.
          const shell = String(surface.snapshot().metadata?.shell ?? "");
          const workflowStop: WorkflowCommandStop | undefined = workflowRun
            ? { hardStop: () => registry.stopSurface(terminalId).catch(() => false), graceMs: WORKFLOW_STOP_GRACE_MS }
            : undefined;
          const execPromise = executeInTerminal(
            surface,
            buildAgentCommand(command, shell, await resolveAgentCommandEnv(resolveAgentEnv, context)),
            workflowRun ? timeout : yieldTimeMs,
            shell,
            context.projectRoot,
            context.onOutputChunk,
            context.signal,
            secretInput
              ? (prompt, meta) => secretInput.requestSecret({
                  sessionId: context.sessionId,
                  userId: context.userId,
                  title: input.elevated && /\[sudo\]/i.test(prompt)
                    ? "Administrator password"
                    : isSshSecretPrompt(command, prompt) ? "SSH password" : "Terminal input required",
                  prompt: input.elevated
                    ? elevatedPasswordPrompt(input.reason, prompt, meta.retry)
                    : meta.retry ? `Not accepted — try again. ${prompt}` : prompt,
                  requestedBy: "terminal.run",
                  command: input.command,
                  timeoutMs: 120_000,
                })
              : undefined,
            ({ raw, completionToken, cleanup }) => {
              movedToBackground = backgroundCommandMonitor.track({
                sessionId: context.sessionId, terminalId, command, surface,
                executionId: context.actionId,
                maxWatchMs: Math.max(1, timeout - (Date.now() - startedAt)),
                onCancel: stopExecution, onTimeout: stopExecution,
                initialOutput: raw, startedAt, completionToken, shell,
                onComplete: ({ output }) => {
                  sessionWaits.clear(backgroundWaitKey(terminalId));
                  completeManagedTerminalExecution(
                    terminalId, context.actionId,
                    getTerminalCommandDoneEndOffset(surface, outputOffset) ?? getTerminalOutputOffset(surface),
                    output, context, ws,
                  );
                },
                onStop: () => {
                  sessionWaits.clear(backgroundWaitKey(terminalId));
                  cleanup();
                  clearManagedTerminalExecution(terminalId, context.actionId, context, ws);
                },
              });
              if (movedToBackground) {
                setManagedTerminalExecution(terminalId, context, command, outputOffset, true, true, ws);
                sessionWaits.raise({
                  key: backgroundWaitKey(terminalId),
                  kind: "background",
                  sessionId: context.sessionId,
                  label: "Background command running",
                  detail: `Waiting for terminal ${terminalId} to finish`,
                });
              }
              return movedToBackground;
            },
            workflowStop,
          );

          // A workflow command must not be raced against its abort: the caller would
          // release its worker while the process may still run. Its abort settles on the exit.
          result = context.signal && !workflowRun
            ? await raceAbort(execPromise, context.signal)
            : await execPromise;
          outputEndOffset = getTerminalCommandDoneEndOffset(surface, outputOffset)
            ?? getTerminalOutputOffset(surface);
          if (!movedToBackground) completeManagedTerminalExecution(
            terminalId,
            context.actionId,
            outputEndOffset,
            result.output,
            context,
            ws,
          );
        } finally {
          if (!movedToBackground) clearManagedTerminalExecution(terminalId, context.actionId, context, ws);
        }

        const terminalOutput = "getRecentOutputSince" in surface
          && typeof surface.getRecentOutputSince === "function"
          ? cleanChunk(
              surface.getRecentOutputSince(outputOffset, outputEndOffset ?? undefined),
            ).trimEnd()
          : result.output;

        // Raw-ish twin of `terminalOutput`, kept for the chat card only: the UI
        // replays it through xterm so a settled card looks like the live view
        // (colours, progress bars) instead of a grey block of stripped text.
        // `terminalOutput` stays plain for the model; agent-loop.ts drops this
        // key before the result enters the conversation history.
        const terminalOutputAnsi = "getRecentOutputSince" in surface
          && typeof surface.getRecentOutputSince === "function"
          ? cleanChunkPreservingSgr(
              surface.getRecentOutputSince(outputOffset, outputEndOffset ?? undefined),
            ).trimEnd()
          : result.output;

        // One runaway `grep`/`cat` can dump megabytes of generated/minified text
        // into model context. Every copy handed out is bounded per line and
        // overall, and a flood note explains the elision instead of leaving the
        // model to guess why output looks clipped.
        const outputStats = terminalOutputStatsFor(result.output);
        const floodNote = outputStats ? describeTerminalOutputFlood(outputStats) : null;
        const modelOutput = truncateTerminalToolOutput(result.output);
        const modelTerminalOutput = truncateTerminalToolOutput(
          dedupeTerminalEchoForModel(terminalOutput, result.output),
        );
        const uiTerminalOutputAnsi = truncateTerminalAnsiEcho(terminalOutputAnsi);

        if (movedToBackground) {
          backgroundCommandMonitor.announceYield(context.sessionId, context.actionId);
          return {
            ok: true,
            message: `Command is still running after the ${yieldTimeMs}ms initial wait. Check for independent work now and keep going if any remains. If every next step depends on this result, yield for automatic completion. Use terminal.execution with terminalId and executionId to inspect progress or cancel; do not rerun it.`
              + (floodNote ? ` [${floodNote}]` : ""),
            data: { output: modelOutput, terminalOutput: modelTerminalOutput, terminalOutputAnsi: uiTerminalOutputAnsi,
              exitCode: null, timedOut: false, yielded: true, executionId: context.actionId, outputStats: outputStats ?? undefined,
              terminalId, outputOffset, isBackground: true, watched: true, timeoutMs: timeout },
          };
        }

        const ok = !result.timedOut && result.exitCode === 0 && !result.interactionRequired;
        // Preserve foreground results in the same session-scoped history as yielded commands.
        backgroundCommandMonitor.recordCompletedExecution(context.sessionId, {
          terminalId, executionId: context.actionId,
          status: result.timedOut ? "timed_out" : ok ? "completed" : "failed",
          exitCode: result.exitCode, output: result.output.slice(-16_000), durationMs: Date.now() - startedAt,
        });

        let pagerDetected = result.timedOut && detectPagerPrompt(result.output);
        if (!pagerDetected && result.pagerEscaped) pagerDetected = true;
        const needsInteraction = Boolean(result.interactionRequired)
          || (result.timedOut && (detectInteractivePrompt(result.output) || pagerDetected));
        const reason = result.timedOut
          ? `timed out after ${timeout}ms (timeout guards are always finite — re-run with a larger \`timeout\` up to the cap if this command is legitimately long, or use isBackground for indefinite processes)`
          : result.exitCode == null
            ? "exit status unavailable"
            : `exit code ${result.exitCode}`;
        let message = ok ? "Command completed (exit code 0)" : `Command failed (${reason})`;
        if (pagerDetected) {
          message += " [pager detected — auto-exited]";
        } else if (needsInteraction) {
          message += " [user interaction required in terminal]";
        }
        if (isNew) message += ` [new terminal ${terminalId}]`;
        if (warning) message += ` [${warning}]`;
        if (floodNote) message += ` [${floodNote}]`;

        if (needsInteraction) {
          ws?.sendUICommand(
            {
              command: "terminal.focus",
              data: {
                terminalId,
                reason: "interactive-input-required",
                message: "This command is waiting for input in the terminal (for example a sudo password).",
              },
            },
            context.sessionId,
          );
          sessionWaits.raise({
            key: terminalWaitKey(terminalId),
            kind: "terminal",
            sessionId: context.sessionId,
            label: "Waiting for terminal input",
            detail: pagerDetected
              ? `A pager is holding terminal ${terminalId}`
              : `Terminal ${terminalId} is blocked on an interactive prompt`,
          });
        } else {
          sessionWaits.clear(terminalWaitKey(terminalId));
        }

        console.log(
          `[terminal.run] ${message}; output (${result.output.length} chars): ${JSON.stringify(result.output.slice(0, 500))}`,
        );

        return {
          ok,
          message,
          data: {
            output: modelOutput,
            terminalOutput: modelTerminalOutput,
            terminalOutputAnsi: uiTerminalOutputAnsi,
            outputStats: outputStats ?? undefined,
            outputFilter: result.outputFilter ?? undefined,
            exitCode: result.exitCode,
            timedOut: result.timedOut,
            terminalId,
            executionId: context.actionId,
            outputOffset,
            outputEndOffset,
            needsInteraction,
            pagerEscaped: Boolean(result.pagerEscaped),
            timeoutMs: timeout,
          },
        };
      } catch (err) {
        if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
        return {
          ok: false,
          message: err instanceof Error ? err.message : "Command failed",
        };
      }
    },
  };
}

/**
 * A new command means this chat is no longer stuck on an old interactive prompt
 * (sudo password, `read`, pager escape, …), so the chat-row wait must go.
 */
function clearTerminalWaits(sessionId: string): void {
  for (const wait of sessionWaits.list(sessionId)) {
    if (wait.kind === "terminal") sessionWaits.clear(wait.key);
  }
}

export function createJaitTerminalTool(
  registry: SurfaceRegistry,
  sandboxManager = new SandboxManager(),
  ws?: WsControlPlane,
  secretInput?: SecretInputService,
  resolveAgentEnv?: AgentEnvResolver,
  resolveDefaultSandbox?: DefaultSandboxResolver,
  sshDeps: TerminalSshDependencies = {},
): ToolDefinition<TerminalRunInput> {
  const base = createTerminalRunTool(registry, sandboxManager, ws, secretInput, resolveAgentEnv, resolveDefaultSandbox, sshDeps);
  return {
    ...base,
    name: "jait.terminal",
    tier: "standard",
    description:
      "Jait terminal MCP tool. Execute a shell command in Jait and optionally target an existing terminal by terminalId. " +
      "Use this when the user refers to a specific terminal or wants commands run in the integrated terminal. " +
      "Every command runs as a live terminal inside the chat card, so do not create a separate terminal surface first. " +
      "Commands return their result or yield after 10 seconds with partial output, terminalId and executionId. The execution continues with automatic completion notification. " +
      "Use terminal.execution to inspect progress or cancel. timeout is a separate process deadline (1 hour default, 24 hour maximum); do not rerun a running command. " +
      "Set isBackground: true for a startup snapshot, useful for servers, " +
      "watchers, and daemons. Background calls return a startup output snapshot after a brief idle wait; Jait notifies you when they finish. Continue independent work or end your turn to await completion; do not send another command to a busy terminal. " +
      "Agent commands are automatically hardened against pagers/editors (PAGER=cat, GIT_EDITOR=true, …), so `git log`, man pages, and commit/rebase editors can never wedge the call. " +
      "Set nodeId to run on another connected device such as a Windows PC (see computer.targets for ids); \"gateway\" forces the gateway itself. " +
      "Set ssh to run on a remote Linux host over SSH in the foreground; elevated:true then uses remote sudo. ssh cannot be combined with nodeId or background/terminal-reuse options.",
  };
}

export function createTerminalStreamTool(registry: SurfaceRegistry): ToolDefinition<TerminalStreamInput> {
  return {
    name: "terminal.stream",
    description: "Start a new streaming terminal session (output sent via WebSocket). Use when you need an interactive terminal.",
    tier: "standard",
    category: "terminal",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        sessionId: { type: "string", description: "Session to attach the terminal to" },
        projectRoot: { type: "string", description: "Working directory for the terminal" },
        cols: { type: "number", description: "Terminal width in columns" },
        rows: { type: "number", description: "Terminal height in rows" },
      },
      required: ["sessionId"],
    },
    async execute(input: TerminalStreamInput, context: ToolContext): Promise<ToolResult> {
      const termId = `term-${uuidv7()}`;
      const projectRoot = input.projectRoot ?? context.projectRoot;

      const surface = await registry.startSurface("terminal", termId, {
        sessionId: input.sessionId || context.sessionId,
        userId: context.userId,
        projectRoot,
      });

      return {
        ok: true,
        message: `Terminal started: ${termId}`,
        data: {
          terminalId: termId,
          ...surface.snapshot(),
        },
      };
    },
  };
}
