/**
 * Deterministic authorization for tool calls made by workflow workers. It runs
 * before the consent-aware executor, so a call that is outside the task's tools,
 * its workspace or its declared claims is refused without asking the owner.
 * Consent still applies to every call that passes.
 */
import { dirname, isAbsolute, relative, resolve, sep } from "node:path";
import { existsSync, realpathSync } from "node:fs";
import { isNamedResourceKey, pathIsProtected, PROJECT_ROOT_KEY, type ResourceClaims } from "./resources.js";

export type WorkspaceMode = "read" | "write";

export const WORKFLOW_READ_TOOLS: readonly string[] = ["file.read", "file.list"];
export const WORKFLOW_WRITE_TOOLS: readonly string[] = ["file.read", "file.list", "file.write", "file.patch"];

/** Tools that read paths in the workspace. Their `path` must fall under the declared reads or writes. */
const PATH_READ_TOOLS = new Set(["file.read", "file.list", "file.stat", "search"]);
/** Tools that change files. Their `path` must fall under the declared writes and outside protected paths. */
const MUTATING_TOOLS = new Set(["file.write", "file.patch"]);
/** Arguments a workflow worker may pass to terminal.run. Others (terminalId, nodeId, elevated, sandbox, ...) are refused. */
const TERMINAL_ARGS = new Set(["command", "timeout"]);
const WEB_SEARCH_ARGS = new Set(["query", "provider", "limit"]);
const WEB_FETCH_ARGS = new Set(["url", "method", "maxBytes"]);
const MAX_COMMAND = 4000;
const MAX_TERMINAL_TIMEOUT_MS = 86_400_000;

export type ToolAuthorization = { ok: true } | { ok: false; reason: string };

/** The file tools for a workspace mode: what a task gets when its plan lists no tools. */
export function allowedWorkflowTools(mode: WorkspaceMode): readonly string[] {
  return mode === "write" ? WORKFLOW_WRITE_TOOLS : WORKFLOW_READ_TOOLS;
}

export interface WorkflowToolCall {
  tool: string;
  args: unknown;
  /** The task's workspace mode, or null when the task has no workspace. */
  mode: WorkspaceMode | null;
  /** Absolute path of the task workspace the worker was given, or null when it has none. */
  workspaceRoot: string | null;
  claims: ResourceClaims;
  /** Tools the plan grants the task. Absent means the file tools for the mode. */
  tools?: readonly string[];
}

export function authorizeWorkflowToolCall(call: WorkflowToolCall): ToolAuthorization {
  const granted = call.tools ?? (call.mode ? allowedWorkflowTools(call.mode) : []);
  if (!granted.includes(call.tool)) {
    return deny(`tool ${call.tool} is not available to this workflow task`);
  }
  if (call.tool === "web.search") return checkArgs(call.args, WEB_SEARCH_ARGS, call.tool) ?? checkWebSearch(call.args);
  if (call.tool === "web.fetch") return checkArgs(call.args, WEB_FETCH_ARGS, call.tool) ?? checkWebFetch(call.args);
  if (call.tool === "codegraph.query" || call.tool === "codegraph.path") return { ok: true };
  if (call.tool === "terminal.run") return checkTerminal(call);
  if (!PATH_READ_TOOLS.has(call.tool) && !MUTATING_TOOLS.has(call.tool)) {
    return deny(`tool ${call.tool} has no workflow guard`);
  }
  if (!call.workspaceRoot || !call.mode) return deny(`${call.tool} needs a task workspace`);
  const mutating = MUTATING_TOOLS.has(call.tool);
  if (mutating && call.mode !== "write") return deny(`tool ${call.tool} is not available to a ${call.mode} workflow task`);

  const requested = pathArgument(call.args);
  if (requested === null) return deny("path must be a string without control characters");

  const absoluteRoot = resolve(call.workspaceRoot);
  const absolutePath = resolve(absoluteRoot, requested);
  const relativePath = projectRelative(absoluteRoot, absolutePath);
  if (relativePath === null) return deny(`path ${requested} is outside the task workspace`);
  if (!realpathInside(absolutePath, absoluteRoot)) return deny(`path ${requested} resolves outside the task workspace`);

  const declared = mutating ? call.claims.writes : [...call.claims.reads, ...call.claims.writes];
  if (!covers(declared, relativePath)) {
    return deny(`path ${relativePath} is outside the declared ${mutating ? "writes" : "reads and writes"} of this task`);
  }
  if (mutating && pathIsProtected(relativePath, call.claims.protects)) {
    return deny(`path ${relativePath} is protected for this task: nothing there may be created, changed or deleted`);
  }
  return { ok: true };
}

function deny(reason: string): ToolAuthorization {
  return { ok: false, reason };
}

function record(args: unknown): Record<string, unknown> | null {
  return typeof args === "object" && args !== null && !Array.isArray(args) ? (args as Record<string, unknown>) : null;
}

/** Refuses arguments outside the allowed set, so a worker cannot widen a tool's reach. */
function checkArgs(args: unknown, allowed: ReadonlySet<string>, tool: string): ToolAuthorization | null {
  const fields = record(args);
  if (!fields) return deny(`${tool} needs an arguments object`);
  const extra = Object.keys(fields).filter((key) => !allowed.has(key) && fields[key] !== undefined);
  return extra.length > 0 ? deny(`${tool} does not accept ${extra.join(", ")} in a workflow task`) : null;
}

function checkWebSearch(args: unknown): ToolAuthorization {
  const query = record(args)?.query;
  return typeof query === "string" && query.trim().length > 0 && query.length <= 1000
    ? { ok: true }
    : deny("web.search needs a query of 1-1000 characters");
}

/** Workers may only read the web: GET over http or https, no request body and no credentials in the URL. */
function checkWebFetch(args: unknown): ToolAuthorization {
  const fields = record(args) ?? {};
  if (fields.method !== undefined && String(fields.method).toUpperCase() !== "GET") {
    return deny("web.fetch is read-only in a workflow task: only GET is allowed");
  }
  if (typeof fields.url !== "string" || fields.url.length > 4000) return deny("web.fetch needs a url");
  let url: URL;
  try {
    url = new URL(fields.url);
  } catch {
    return deny("web.fetch url is not a valid URL");
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") return deny("web.fetch only fetches http and https URLs");
  if (url.username || url.password) return deny("web.fetch urls must not carry credentials");
  return { ok: true };
}

/**
 * Commands only run in the task's own worktree (the executor's working directory),
 * in the foreground, on the gateway itself. Consent applies to every command.
 */
function checkTerminal(call: WorkflowToolCall): ToolAuthorization {
  if (call.mode !== "write" || !call.workspaceRoot) return deny("terminal.run needs a writing task with its own worktree");
  const invalidArgs = checkArgs(call.args, TERMINAL_ARGS, "terminal.run");
  if (invalidArgs) return invalidArgs;
  const fields = record(call.args) ?? {};
  const command = fields.command;
  if (typeof command !== "string" || !command.trim() || command.length > MAX_COMMAND) {
    return deny(`terminal.run needs a command of 1-${MAX_COMMAND} characters`);
  }
  if ([...command].some((char) => char.charCodeAt(0) < 32 && char !== "\n" && char !== "\t")) {
    return deny("terminal.run command must not contain control characters");
  }
  if (fields.timeout !== undefined && (typeof fields.timeout !== "number" || fields.timeout <= 0 || fields.timeout > MAX_TERMINAL_TIMEOUT_MS)) {
    return deny("terminal.run timeout must be a positive number of milliseconds up to 24 hours");
  }
  return { ok: true };
}

/** `file.list` and `search` may omit the path, which means the workspace root. */
function pathArgument(args: unknown): string | null {
  if (typeof args !== "object" || args === null) return null;
  const path = (args as Record<string, unknown>).path;
  if (path === undefined) return ".";
  if (typeof path !== "string" || path.length > 4096 || [...path].some((char) => char.charCodeAt(0) < 32)) return null;
  return path;
}

function projectRelative(root: string, path: string): string | null {
  const rel = relative(root, path);
  if (rel === "") return PROJECT_ROOT_KEY;
  if (rel === ".." || rel.startsWith(`..${sep}`) || isAbsolute(rel)) return null;
  return rel.split(sep).join("/");
}

function covers(declared: readonly string[], path: string): boolean {
  return declared.some((claim) => {
    if (isNamedResourceKey(claim)) return false;
    return claim === PROJECT_ROOT_KEY || path === claim || path.startsWith(`${claim}/`);
  });
}

/** Rejects symlinks that lead out of the workspace, checking the deepest existing ancestor for new paths. */
function realpathInside(path: string, root: string): boolean {
  try {
    let probe = path;
    while (!existsSync(probe)) {
      const parent = dirname(probe);
      if (parent === probe) break;
      probe = parent;
    }
    const real = realpathSync(probe);
    const realRoot = realpathSync(root);
    return real === realRoot || real.startsWith(`${realRoot}${sep}`);
  } catch {
    return false;
  }
}
