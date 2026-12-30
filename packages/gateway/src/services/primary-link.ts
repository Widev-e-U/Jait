import { getStateDirectory } from "../state-directory.js";
/**
 * PrimaryLink — link a deployed gateway to an upstream/primary gateway as a
 * browseable filesystem node.
 *
 * When `JAIT_PRIMARY_GATEWAY` is configured, this gateway opens an outbound
 * WebSocket to the primary, registers itself via `fs.register-node`, and then
 * answers the primary's `fs.browse-request` / `fs.roots-request` /
 * `fs.op-request` messages from its own local disk. This makes the node appear
 * (and be openable/editable) in the primary's Open Project modal — mirroring
 * exactly what the Desktop desktop client does, so the primary needs zero
 * changes (it reuses its existing proxyFsBrowse/proxyFsRoots/proxyFsOp paths).
 *
 * The link is purely additive and off by default: with no primary configured,
 * nothing here runs.
 */

import { WebSocket } from "ws";
import { readFile, writeFile, mkdir, readdir, stat as fsStat, access, open } from "node:fs/promises";
import { constants, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve, dirname } from "node:path";
import { homedir, hostname, platform } from "node:os";
import { createHash, randomUUID } from "node:crypto";
import { exec, execFile, spawn, type ChildProcess } from "node:child_process";
import { promisify } from "node:util";
import { createRequire } from "node:module";
import { NODE_PROTOCOL_VERSION } from "@jait/shared";
import { prepareUpdate, discardUpdate, launchSystemdUpdate } from "../../bin/safe-update.mjs";
import { TerminalSurface } from "../surfaces/terminal.js";
import { PathGuard } from "../security/path-guard.js";
import { MAX_COMMAND_TIMEOUT_MS, resolveCommandTimeoutMs } from "../lib/command-timeout.js";
import type { ToolResult } from "../tools/contracts.js";
import {
  PROJECT_SEARCH_DEFAULT_RESULTS,
  ProjectSearchUnavailableError,
  normalizeProjectSearchLimit,
  searchProject,
  type ProjectSearchMode,
} from "./project-search.js";

const execAsync = promisify(exec);
const { version: APP_VERSION } = createRequire(import.meta.url)("../../package.json") as { version: string };

/** Tail of a background command's output reported back to the gateway. */
const BACKGROUND_MAX_OUTPUT_CHARS = 4000;
const BACKGROUND_MAX_BUFFER_BYTES = 10 * 1024 * 1024;
const NODE_REGISTRATION_TIMEOUT_MS = 15_000;

/** Directories to hide from browse listings (mirror of routes/filesystem.ts) */
const HIDDEN = new Set([
  "$RECYCLE.BIN", "System Volume Information", "$WinREAgent",
  "DumpStack.log.tmp", "pagefile.sys", "hiberfil.sys", "swapfile.sys",
]);

type FsPlatform = "windows" | "macos" | "linux" | "android" | "ios";

interface BrowseEntry { name: string; path: string; type: "dir" | "file" }

export interface PrimaryLinkStatusEvent {
  state: "connecting" | "connected" | "disconnected" | "error";
  message: string;
}

export interface PrimaryLinkOptions {
  /** Primary gateway URL — http(s)://, ws(s)://, or bare host:port. */
  primaryGateway: string;
  /** HTTP health port, absent for node-only instances. */
  updatePort?: number;
  /** Optional bearer token (JWT) for the primary's WS auth. */
  primaryToken?: string;
  /** Require a scoped credential and acknowledgement before serving node operations. */
  requirePairing?: boolean;
  /** Display name for this node (defaults to hostname). */
  nodeName?: string;
  /** Optional provider list to advertise (e.g. detected CLIs). */
  providers?: string[];
  /** Suppress stdout/stderr log lines (used while a fullscreen TUI owns the terminal). */
  quiet?: boolean;
  /** Optional callback for connection status transitions. */
  onStatus?: (event: PrimaryLinkStatusEvent) => void;
}

// Every tool this headless node can execute remotely. MUST stay in sync with
// REMOTE_EXECUTABLE_TOOLS in packages/gateway/src/tools/remote-executor.ts —
// the gateway only proxies tools in that allow-list, and every entry there
// must be implemented here (and in the desktop app's desktop-main.ts).
const NODE_TOOLS = [
  "terminal.run",
  "jait.terminal",
  "execute",
  "read",
  "file.read",
  "edit",
  "file.write",
  "file.patch",
  "file.list",
  "file.stat",
  "image.view",
  "search",
  "file.search",
  "os.query",
] as const;

function detectPlatform(): FsPlatform {
  const p = platform();
  if (p === "win32") return "windows";
  if (p === "darwin") return "macos";
  return "linux";
}

/** Stable per-machine node id, persisted under ~/.jait/node-id. */
function getNodeId(requirePersistence: boolean): string {
  const idPath = join(getStateDirectory(), "node-id");
  try {
    mkdirSync(dirname(idPath), { recursive: true, mode: 0o700 });
    try {
      const id = `node-${randomUUID()}`;
      writeFileSync(idPath, id, { mode: 0o600, flag: "wx" });
      return id;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
      const existing = readFileSync(idPath, "utf8").trim();
      if (existing) return existing;
      throw new Error("Node identity file is empty");
    }
  } catch {
    if (requirePersistence) throw new Error("Could not load or save the local node identity.");
    return `node-${hostname()}`;
  }
}

/** Normalize a primary gateway URL into a ws:// or wss:// origin. */
function toWsUrl(input: string, token?: string): string {
  let url = input.trim();
  if (/^https:\/\//i.test(url)) url = url.replace(/^https:\/\//i, "wss://");
  else if (/^http:\/\//i.test(url)) url = url.replace(/^http:\/\//i, "ws://");
  else if (!/^wss?:\/\//i.test(url)) url = `ws://${url}`;
  // Strip any trailing slash, then add the token query if provided.
  url = url.replace(/\/+$/, "");
  if (token) url += `?token=${encodeURIComponent(token)}`;
  return url;
}

export type PrimaryProjectSearchResult =
  | {
      query: string;
      mode: "files";
      files: Array<{ path: string; name: string }>;
      limited: boolean;
    }
  | {
      query: string;
      mode: "content";
      matches: Array<{ file: string; line: number; content: string }>;
      limited: boolean;
    };

export async function runPrimaryProjectSearch(options: {
  root: string;
  query: string;
  mode: ProjectSearchMode;
  limit?: number;
  include?: string;
  isRegexp?: boolean;
  includeIgnoredFiles?: boolean;
}): Promise<PrimaryProjectSearchResult> {
  const result = await searchProject(options);
  if (result.mode === "files") {
    return {
      query: result.query,
      mode: result.mode,
      limited: result.limited,
      files: result.files.map(({ relativePath, name }) => ({ path: relativePath, name })),
    };
  }
  return {
    query: result.query,
    mode: result.mode,
    limited: result.limited,
    matches: result.matches.map(({ relativePath, line, content }) => ({
      file: relativePath,
      line,
      content,
    })),
  };
}

export async function runPrimarySearchTool(
  args: Record<string, unknown>,
  projectRoot?: string,
  pathGuard?: PathGuard,
): Promise<ToolResult> {
  const pattern = String(args["pattern"] ?? args["query"] ?? "");
  const mode: ProjectSearchMode = args["mode"] === "files" ? "files" : "content";
  const baseRoot = resolve(projectRoot ?? homedir());
  const requestedPath = typeof args["path"] === "string" ? args["path"] : "";
  const root = requestedPath ? resolve(baseRoot, requestedPath) : baseRoot;

  try {
    const limit = normalizeProjectSearchLimit(args["limit"], PROJECT_SEARCH_DEFAULT_RESULTS);
    const include = typeof args["include"] === "string" ? args["include"] : undefined;
    const includeIgnoredFiles = args["includeIgnoredFiles"] === true;
    if (mode === "files") {
      const result = await searchProject({
        root,
        query: pattern,
        mode,
        limit,
        includeIgnoredFiles,
        pathGuard,
      });
      if (result.mode !== "files") throw new Error("Unexpected project search mode");
      const files = result.files.map((file) => file.path);
      const suffix = result.limited
        ? ` (stopped at the ${limit}-result limit — narrow the pattern to see the rest)`
        : "";
      return {
        ok: true,
        message: files.length === 0
          ? `No files matching "${pattern}"`
          : `Found ${files.length} file${files.length === 1 ? "" : "s"} matching "${pattern}"${suffix}`,
        data: { pattern, files },
      };
    }

    const runContentSearch = (isRegexp: boolean) => searchProject({
      root,
      query: pattern,
      mode,
      limit,
      include,
      isRegexp,
      includeIgnoredFiles,
      pathGuard,
    });
    const initialMode = args["isRegexp"] === true;
    let retriedAs: "regex" | "literal" | null = null;
    let result = await runContentSearch(initialMode);
    if (result.mode !== "content") throw new Error("Unexpected project search mode");
    if (result.matches.length === 0) {
      // Opportunistic retry with the opposite interpretation; if the pattern is
      // not valid the other way, keep the original empty result.
      try {
        const retry = await runContentSearch(!initialMode);
        if (retry.mode !== "content") throw new Error("Unexpected project search mode");
        if (retry.matches.length > 0) {
          result = retry;
          retriedAs = initialMode ? "literal" : "regex";
        }
      } catch {
        // Keep the original empty result.
      }
    }
    const matches = result.matches.map(({ file, line, content }) => ({ file, line, content }));
    const limitSuffix = result.limited
      ? ` (stopped at the ${limit}-result limit — narrow the pattern to see the rest)`
      : "";
    const retrySuffix = retriedAs ? ` (retried as ${retriedAs})` : "";
    return {
      ok: true,
      message: (matches.length === 0
        ? `No matches for "${pattern}"`
        : `Found ${matches.length} match${matches.length === 1 ? "" : "es"} for "${pattern}"${limitSuffix}${retrySuffix}`),
      data: { pattern, matches },
    };
  } catch (error) {
    return {
      ok: false,
      message: error instanceof Error ? error.message : "Search failed",
      ...(error instanceof ProjectSearchUnavailableError ? { data: { reason: error.reason } } : {}),
    };
  }
}

async function readScopedFile(path: string): Promise<string> {
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    if (!(await file.stat()).isFile()) throw new Error("Terminal chat can only read regular files.");
    return await file.readFile("utf8");
  } finally {
    await file.close();
  }
}

async function writeScopedFile(path: string, content: string, create: boolean): Promise<void> {
  const flags = constants.O_WRONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK;
  const file = await open(path, create ? flags | constants.O_CREAT : flags);
  try {
    const info = await file.stat();
    if (!info.isFile() || info.nlink !== 1) throw new Error("Terminal chat can only write regular files with one link.");
    await file.truncate(0);
    await file.writeFile(content, "utf8");
  } finally {
    await file.close();
  }
}

function stopTerminalChatCommand(child: ChildProcess): void {
  if (child.pid === undefined) return;
  if (process.platform === "win32") {
    execFile("taskkill", ["/PID", String(child.pid), "/T", "/F"], (error) => {
      if (error) child.kill("SIGKILL");
    });
    return;
  }
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {
    child.kill("SIGKILL");
  }
}

async function runTerminalChatCommand(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
  const command = args["command"];
  if (typeof command !== "string" || !command.trim()) throw new Error("Missing command");
  if (args["isBackground"] === true || args["elevated"] === true) {
    throw new Error("Terminal chat supports foreground, non-elevated commands.");
  }
  signal.throwIfAborted();
  const rawTimeout = args["timeout"];
  const timeout = Math.min(MAX_COMMAND_TIMEOUT_MS, resolveCommandTimeoutMs(
    typeof rawTimeout === "number" || typeof rawTimeout === "string" ? rawTimeout : undefined,
  ));
  const cwd = args["cwd"] as string;
  return new Promise((resolve, reject) => {
    const child = spawn(command, {
      cwd,
      shell: true,
      // Give the shell and its normal descendants one cancellable process group on POSIX.
      detached: process.platform !== "win32",
      windowsHide: true,
      stdio: ["ignore", "pipe", "pipe"],
      env: { ...process.env, GIT_TERMINAL_PROMPT: "0" },
    });

    const chunks: string[] = [];
    let bytes = 0;
    let stopped: "canceled" | "timeout" | "output" | undefined;
    const stop = (reason: NonNullable<typeof stopped>) => {
      if (stopped) return;
      stopped = reason;
      stopTerminalChatCommand(child);
    };
    const timer = setTimeout(() => stop("timeout"), timeout);
    const cancel = () => stop("canceled");
    signal.addEventListener("abort", cancel, { once: true });
    const cleanup = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", cancel);
    };
    const append = (chunk: string) => {
      if (stopped) return;
      bytes += Buffer.byteLength(chunk);
      if (bytes > BACKGROUND_MAX_BUFFER_BYTES) {
        stop("output");
        return;
      }
      chunks.push(chunk);
    };
    child.stdout.setEncoding("utf8").on("data", append);
    child.stderr.setEncoding("utf8").on("data", append);
    child.once("error", (error) => {
      cleanup();
      reject(error);
    });
    child.once("close", (exitCode) => {
      cleanup();
      const ok = exitCode === 0 && !stopped;
      const message = {
        canceled: "Command canceled",
        timeout: `Command timed out after ${timeout}ms`,
        output: "Command exceeded the output limit",
      };
      resolve({
        ok,
        message: stopped ? message[stopped] : `Command ${ok ? "completed" : "failed"} (exit code ${exitCode ?? "unknown"})`,
        data: { output: chunks.join("").trim() || "(no output)", exitCode, timedOut: stopped === "timeout" },
      });
    });
  });
}

export class PrimaryLink {
  private ws: WebSocket | null = null;
  private stopped = false;
  private reconnectDelay = 1000;
  private readonly maxReconnectDelay = 30_000;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private registrationTimer?: ReturnType<typeof setTimeout>;
  private readonly terminalSessions = new Map<string, TerminalSurface>();
  readonly nodeId: string;
  private bootstrapToken?: string;
  private readonly terminalChatScopes = new Map<string, PathGuard>();
  private readonly terminalChatCommands = new Map<string, { root: string; controller: AbortController }>();
  private startup?: { ready: () => void; fail: (message: string) => void };

  private get credentialPath(): string {
    const key = createHash("sha256").update(this.opts.primaryGateway).digest("hex").slice(0, 24);
    return join(getStateDirectory(), "node-pairings", key + ".json");
  }

  storedCredential(): string | undefined {
    try {
      const saved = JSON.parse(readFileSync(this.credentialPath, "utf8"));
      if (saved.nodeId === this.nodeId && typeof saved.credential === "string"
        && (!this.opts.requirePairing || saved.credential.startsWith("jait-node-"))) {
        return saved.credential;
      }
    } catch { /* initial pairing */ }
    return undefined;
  }

  private saveCredential(credential: string): void {
    const path = this.credentialPath;
    mkdirSync(dirname(path), { recursive: true, mode: 0o700 });
    const pending = `${path}.${randomUUID()}.tmp`;
    try {
      writeFileSync(pending, JSON.stringify({ nodeId: this.nodeId, credential }), { mode: 0o600, flag: "wx" });
      renameSync(pending, path);
    } finally {
      rmSync(pending, { force: true });
    }
  }

  constructor(private readonly opts: PrimaryLinkOptions) {
    this.nodeId = getNodeId(opts.requirePairing === true);
  }

  hasStoredCredential(): boolean {
    return Boolean(this.storedCredential());
  }

  setTerminalChatProjectRoot(projectRoot?: string): void {
    this.setTerminalChatProjectRoots(projectRoot === undefined ? [] : [projectRoot]);
  }

  /** Keep grants stable while other terminals join or leave the shared node. */
  setTerminalChatProjectRoots(roots: readonly string[]): void {
    const next = new Set(roots);
    for (const root of this.terminalChatScopes.keys()) {
      if (!next.has(root)) {
        this.terminalChatScopes.delete(root);
        this.cancelTerminalChatCommands(root);
      }
    }
    for (const projectRoot of next) {
      if (!this.terminalChatScopes.has(projectRoot)) {
        this.terminalChatScopes.set(projectRoot, new PathGuard({ projectRoot, deniedPaths: [getStateDirectory(), join(homedir(), ".jait")] }));
      }
    }
  }

  private cancelTerminalChatCommands(root?: string): void {
    for (const command of this.terminalChatCommands.values()) {
      if (root === undefined || command.root === root) command.controller.abort();
    }
  }

  startPaired(token?: string): Promise<void> {
    if (this.stopped || this.ws) {
      return Promise.reject(new Error("This node connection has already started or stopped."));
    }
    this.bootstrapToken = token;
    return new Promise((resolve, reject) => {
      this.startup = {
        ready: () => {
          this.startup = undefined;
          resolve();
        },
        fail: (message) => {
          this.startup = undefined;
          this.stop();
          reject(new Error(message));
        },
      };
      this.start();
    });
  }

  start(): void {
    if (this.stopped) return;
    this.connect();
  }

  stop(): void {
    this.stopped = true;
    this.setTerminalChatProjectRoot(undefined);
    this.bootstrapToken = undefined;
    this.startup?.fail("Node setup was interrupted.");
    if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
    clearTimeout(this.registrationTimer);
    for (const terminal of this.terminalSessions.values()) {
      terminal.stop({ reason: "primary link stopped" }).catch(() => {});
    }
    this.terminalSessions.clear();
    this.ws?.close();
    this.ws = null;
  }

  private emitStatus(state: PrimaryLinkStatusEvent["state"], message: string, isError = false): void {
    this.opts.onStatus?.({ state, message });
    if (this.opts.quiet) return;
    if (isError) console.error(`[primary-link] ${message}`);
    else console.log(`[primary-link] ${message}`);
  }

  private connect(): void {
    const paired = this.opts.requirePairing === true;
    const token = paired
      ? this.bootstrapToken ?? this.storedCredential()
      : this.storedCredential() ?? this.opts.primaryToken;
    const url = toWsUrl(this.opts.primaryGateway, paired ? undefined : token);
    const display = url.replace(/token=[^&]+/, "token=***");
    this.emitStatus("connecting", `connecting to primary gateway ${display} as node ${this.nodeId}`);

    let ws: WebSocket;
    try {
      ws = paired && token
        ? new WebSocket(url, { headers: { Authorization: `Bearer ${token}` }, handshakeTimeout: 10_000 })
        : new WebSocket(url);
    } catch {
      if (this.startup) this.startup.fail("Could not open a connection to the gateway.");
      else this.scheduleReconnect();
      return;
    }
    this.ws = ws;

    let registering = false;
    let registered = false;
    let issuedCredential: string | undefined;
    const register = () => {
      registering = true;
      const nodeName = this.opts.nodeName?.trim() || hostname();
      const platform = detectPlatform();
      const providers = this.opts.providers ?? [];
      this.send({
        type: "node.hello",
        payload: {
          id: this.nodeId,
          name: nodeName,
          platform,
          role: "remote",
          pairCredential: true,
          protocolVersion: NODE_PROTOCOL_VERSION,
          appVersion: APP_VERSION,
          capabilities: {
            providers,
            surfaces: ["filesystem", "terminal"],
            tools: [...NODE_TOOLS],
            ...(paired ? { interactiveTerminal: true, terminalChat: true } : {}),
            screenShare: false,
            voice: false,
            preview: false,
            gatewayUpdate: Boolean(this.opts.updatePort && process.env.INVOCATION_ID && process.env.JAIT_ALLOW_REMOTE_UPDATE === "1"),
          },
        },
      });
      this.send({
        type: "fs.register-node",
        payload: {
          id: this.nodeId,
          name: nodeName,
          platform,
          providers,
          ...(paired ? { confirmRegistration: true } : {}),
        },
      });
    };
    const failRegistration = (message: string) => {
      clearTimeout(this.registrationTimer);
      if (this.startup) this.startup.fail(message);
      else {
        this.emitStatus("error", message, true);
        ws.close();
      }
    };

    if (paired) {
      this.registrationTimer = setTimeout(() => {
        failRegistration("Timed out waiting for the gateway to register this node.");
      }, NODE_REGISTRATION_TIMEOUT_MS);
    }

    ws.on("open", () => {
      if (!paired) {
        this.reconnectDelay = 1000;
        register();
      }
    });

    ws.on("message", (raw) => {
      let msg: { type?: string; payload?: Record<string, unknown> };
      try {
        msg = JSON.parse(raw.toString());
      } catch {
        return;
      }
      if (ws !== this.ws || !msg || this.stopped) return;
      if (paired && !registering && msg.type === "session.created") {
        if (msg.payload?.["authenticated"] === true) register();
        else failRegistration("Gateway authorization failed. Run `jait node --pair` to sign in again.");
        return;
      }
      if (msg.type === "node.credential" && msg.payload?.["nodeId"] === this.nodeId) {
        const credential = msg.payload["credential"];
        if (typeof credential !== "string" || !credential.startsWith("jait-node-") || !registering) return;
        if (paired) {
          if (!registered) issuedCredential = credential;
        } else {
          try {
            this.saveCredential(credential);
          } catch {
            this.emitStatus("error", "Could not persist paired credential", true);
          }
        }
        return;
      }
      if (paired && !registered) {
        const errorCode = msg.type === "error" ? msg.payload?.["code"] : undefined;
        if (errorCode === "UNAUTHORIZED") {
          failRegistration("Gateway authorization failed. Run `jait node --pair` to sign in again.");
        } else if (errorCode === "NODE_FORBIDDEN") {
          failRegistration("This gateway account cannot register the saved node identity.");
        } else if (registering && msg.type === "node.registration" && msg.payload?.["id"] === this.nodeId) {
          if (msg.payload["ok"] !== true) {
            failRegistration("The gateway refused to register this node. Check its name and gateway permissions.");
          } else if (!issuedCredential && !token?.startsWith("jait-node-")) {
            failRegistration("The gateway did not issue a node credential. Check the gateway version and pair again.");
          } else {
            const acceptedCredential = issuedCredential ?? this.bootstrapToken;
            if (acceptedCredential?.startsWith("jait-node-")) {
              try {
                this.saveCredential(acceptedCredential);
              } catch {
                failRegistration("Could not save this node's credential locally.");
                return;
              }
            }
            clearTimeout(this.registrationTimer);
            registered = true;
            this.bootstrapToken = undefined;
            this.reconnectDelay = 1000;
            this.startup?.ready();
            this.emitStatus("connected", "node registered with gateway");
          }
        }
        return;
      }
      void this.handleMessage(msg);
    });

    ws.on("close", () => {
      if (this.stopped || ws !== this.ws) return;
      clearTimeout(this.registrationTimer);
      if (this.startup) {
        this.startup.fail("The connection closed before the gateway registered this node.");
        return;
      }
      this.cancelTerminalChatCommands();
      this.emitStatus("disconnected", "disconnected from primary — will reconnect");
      this.scheduleReconnect();
    });

    ws.on("error", () => {
      if (this.stopped || ws !== this.ws) return;
      if (this.startup) this.startup.fail("Could not connect to the gateway. Check the URL and TLS certificate.");
      else this.emitStatus("error", "gateway socket error", true);
      // 'close' will follow and trigger reconnect.
    });
  }

  private scheduleReconnect(): void {
    if (this.stopped) return;
    if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
    const delay = this.reconnectDelay;
    this.reconnectDelay = Math.min(this.reconnectDelay * 2, this.maxReconnectDelay);
    this.reconnectTimer = setTimeout(() => this.connect(), delay);
  }

  private send(msg: Record<string, unknown>): void {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(msg));
    }
  }

  private updateInProgress = false;

  private async handleMessage(msg: { type?: string; payload?: Record<string, unknown> }): Promise<void> {
    const payload = (msg.payload ?? {}) as Record<string, unknown>;
    switch (msg.type) {
      case "node.update-request": {
        const requestId = typeof payload["requestId"] === "string" ? payload["requestId"] : "";
        const version = payload["version"];
        if (!requestId) break;
        try {
          if (process.env.JAIT_ALLOW_REMOTE_UPDATE !== "1") throw new Error("Remote updates are not enabled on this node");
          if (!this.opts.updatePort || !process.env.INVOCATION_ID) throw new Error("Web updates require a systemd-managed gateway with an HTTP health endpoint");
          if (typeof version !== "string" || !/^\d+\.\d+\.\d+$/.test(version)) throw new Error("Invalid version");
          if (this.updateInProgress) throw new Error("An update is already in progress");
          this.updateInProgress = true;
          try {
            const stdout = await new Promise<string>((resolve, reject) => {
              exec("npm view @jait/gateway version", { timeout: 15_000, maxBuffer: 64 * 1024 }, (error, output) => error ? reject(error) : resolve(output));
            });
            const current = APP_VERSION.split(".").map(Number);
            const requested = version.split(".").map(Number);
            const newer = requested.some((part, index) => part > (current[index] ?? 0) && requested.slice(0, index).every((value, i) => value === current[i]));
            if (stdout.trim() !== version || !newer) throw new Error("Requested version is not the latest newer release");
            const plan = await prepareUpdate({ version });
            try { await launchSystemdUpdate(plan, process.env.JAIT_UNIT ?? "jait-gateway", this.opts.updatePort); }
            catch (error) { await discardUpdate(plan); throw error; }
            this.send({ type: "node.update-response", payload: { requestId, result: { ok: true, newVersion: plan.newVersion } } });
          } finally { this.updateInProgress = false; }
        } catch (error) {
          this.send({ type: "node.update-response", payload: { requestId, error: errMsg(error) } });
        }
        break;
      }
      case "fs.browse-request": {
        const requestId = String(payload["requestId"] ?? "");
        try {
          const result = await this.browse(String(payload["path"] ?? homedir()));
          this.send({ type: "fs.browse-response", payload: { requestId, ...result } });
        } catch (err) {
          this.send({ type: "fs.browse-response", payload: { requestId, error: errMsg(err) } });
        }
        break;
      }
      case "fs.roots-request": {
        const requestId = String(payload["requestId"] ?? "");
        try {
          this.send({ type: "fs.roots-response", payload: { requestId, roots: this.roots() } });
        } catch (err) {
          this.send({ type: "fs.roots-response", payload: { requestId, error: errMsg(err) } });
        }
        break;
      }
      case "fs.op-request": {
        const requestId = String(payload["requestId"] ?? "");
        const { requestId: _omit, op, ...params } = payload as { requestId?: string; op?: string } & Record<string, unknown>;
        void _omit;
        try {
          const result = await this.fsOp(String(op ?? ""), params);
          this.send({ type: "fs.op-response", payload: { requestId, result } });
        } catch (err) {
          this.send({ type: "fs.op-response", payload: { requestId, error: errMsg(err) } });
        }
        break;
      }
      case "tool.op-request": {
        const requestId = String(payload["requestId"] ?? "");
        const tool = String(payload["tool"] ?? "");
        const args = (payload["args"] ?? {}) as Record<string, unknown>;
        const projectRoot = typeof payload["projectRoot"] === "string"
          ? payload["projectRoot"]
          : undefined;
        const backgroundId = typeof payload["backgroundId"] === "string"
          ? payload["backgroundId"]
          : undefined;
        const terminalChat = payload["terminalChat"] === true;
        const scope = terminalChat && projectRoot ? this.terminalChatScopes.get(projectRoot) : undefined;
        const socket = this.ws;
        let command: AbortController | undefined;
        const respond = (response: Record<string, unknown>) => {
          if (!terminalChat || socket === this.ws) {
            this.send({ type: "tool.op-response", payload: { requestId, ...response } });
          }
        };
        try {
          if (terminalChat && tool === "terminal.run" && scope) {
            if (!requestId || this.terminalChatCommands.has(requestId)) throw new Error("Invalid terminal chat command request ID.");
            command = new AbortController();
            this.terminalChatCommands.set(requestId, { root: scope.projectRoot, controller: command });
          }
          const checkedArgs = terminalChat ? await this.terminalChatArgs(tool, args, projectRoot, scope) : args;
          if (scope && scope !== this.terminalChatScopes.get(scope.projectRoot)) throw new Error("Terminal chat has closed or changed trusted folders.");
          const result = command
            ? await runTerminalChatCommand(checkedArgs, command.signal)
            : await this.toolOp(tool, checkedArgs, projectRoot, backgroundId, scope);
          if (scope && scope !== this.terminalChatScopes.get(scope.projectRoot)) throw new Error("Terminal chat has closed or changed trusted folders.");
          respond({ result });
        } catch (err) {
          respond({ error: errMsg(err) });
        } finally {
          if (command) this.terminalChatCommands.delete(requestId);
        }
        break;
      }
      case "tool.op-cancel": {
        const requestId = payload["requestId"];
        if (typeof requestId === "string") this.terminalChatCommands.get(requestId)?.controller.abort();
        break;
      }
      case "terminal.op-request": {
        const requestId = typeof payload["requestId"] === "string" ? payload["requestId"] : "";
        const op = String(payload["op"] ?? "");
        try {
          const result = await this.terminalOp(op, payload);
          if (requestId) this.send({ type: "terminal.op-response", payload: { requestId, result } });
        } catch (err) {
          if (requestId) this.send({ type: "terminal.op-response", payload: { requestId, error: errMsg(err) } });
        }
        break;
      }
      default:
        // Provider requests are not served here; the headless node exposes
        // filesystem and terminal/tool execution to the primary gateway.
        break;
    }
  }

  private async terminalOp(op: string, params: Record<string, unknown>): Promise<unknown> {
    const terminalId = String(params["terminalId"] ?? "");
    if (!terminalId) throw new Error("Missing terminalId");

    switch (op) {
      case "start": {
        const existing = this.terminalSessions.get(terminalId);
        if (existing) {
          const snapshot = existing.snapshot();
          return { ok: true, pid: snapshot.metadata.pid ?? null, shell: snapshot.metadata.shell ?? null, reused: true };
        }
        if (params["reuseOnly"] === true) {
          throw new Error(`Terminal ${terminalId} is not running on this node`);
        }
        const projectRoot = resolve(String(params["projectRoot"] ?? process.cwd()));
        const sessionId = String(params["sessionId"] ?? "default");
        const shell = typeof params["shell"] === "string" ? params["shell"] : undefined;
        const cols = typeof params["cols"] === "number" ? params["cols"] : 120;
        const rows = typeof params["rows"] === "number" ? params["rows"] : 30;
        const terminal = new TerminalSurface(terminalId, { ...(shell ? { shell } : {}), cols, rows });
        terminal.onOutput = (data) => this.send({ type: "terminal.output", payload: { terminalId, data } });
        terminal.onExit = (exitCode, signal) => {
          this.terminalSessions.delete(terminalId);
          this.send({ type: "terminal.exit", payload: { terminalId, exitCode, signal: signal ?? null } });
        };
        this.terminalSessions.set(terminalId, terminal);
        try {
          await terminal.start({ sessionId, projectRoot });
        } catch (err) {
          this.terminalSessions.delete(terminalId);
          throw err;
        }
        const snapshot = terminal.snapshot();
        return { ok: true, pid: snapshot.metadata.pid ?? null, shell: snapshot.metadata.shell ?? null, reused: false };
      }
      case "input": {
        const terminal = this.terminalSessions.get(terminalId);
        if (!terminal) return { ok: false, message: "Terminal is not running" };
        terminal.write(String(params["data"] ?? ""));
        return { ok: true };
      }
      case "resize": {
        const terminal = this.terminalSessions.get(terminalId);
        if (!terminal) return { ok: false, message: "Terminal is not running" };
        const cols = typeof params["cols"] === "number" ? params["cols"] : 120;
        const rows = typeof params["rows"] === "number" ? params["rows"] : 30;
        terminal.resize(cols, rows);
        return { ok: true };
      }
      case "stop": {
        const terminal = this.terminalSessions.get(terminalId);
        if (terminal) {
          this.terminalSessions.delete(terminalId);
          await terminal.stop({ reason: "remote terminal stopped" });
        }
        return { ok: true };
      }
      default:
        throw new Error(`Unsupported terminal op: ${op}`);
    }
  }

  // ── Filesystem operations (local disk) ────────────────────────────

  private roots(): BrowseEntry[] {
    const home = homedir();
    const roots: BrowseEntry[] = [];
    if (process.platform === "win32") {
      // Minimal: list C:\; a full drive scan isn't needed for Linux nodes.
      roots.push({ name: "C:", path: "C:\\", type: "dir" });
    } else {
      roots.push({ name: "/", path: "/", type: "dir" });
    }
    roots.push({ name: "Home", path: home, type: "dir" });
    return roots;
  }

  private async browse(dirPath: string): Promise<{ path: string; parent: string | null; entries: BrowseEntry[] }> {
    const target = dirPath === "~" ? homedir() : (dirPath || homedir());
    const resolved = resolve(target);
    const info = await fsStat(resolved);
    if (!info.isDirectory()) throw new Error("Path is not a directory");

    const raw = await readdir(resolved, { withFileTypes: true });
    const entries: BrowseEntry[] = [];
    for (const d of raw) {
      if (d.name.startsWith(".") || HIDDEN.has(d.name)) continue;
      if (d.isDirectory()) entries.push({ name: d.name, path: join(resolved, d.name), type: "dir" });
      else if (d.isFile()) entries.push({ name: d.name, path: join(resolved, d.name), type: "file" });
    }
    entries.sort((a, b) => (a.type !== b.type ? (a.type === "dir" ? -1 : 1) : a.name.localeCompare(b.name)));
    return {
      path: resolved,
      parent: dirname(resolved) !== resolved ? dirname(resolved) : null,
      entries,
    };
  }

  private async fsOp(op: string, params: Record<string, unknown>, scope?: PathGuard): Promise<unknown> {
    switch (op) {
      case "stat": {
        const info = await fsStat(resolve(params["path"] as string));
        return { size: info.size, isDirectory: info.isDirectory(), modified: info.mtime.toISOString() };
      }
      case "read":
      case "git-file-read": {
        const path = resolve(params["path"] as string);
        const content = scope ? await readScopedFile(path) : await readFile(path, "utf-8");
        return { content, size: content.length };
      }
      case "write": {
        const filePath = resolve(params["path"] as string);
        const content = String(params["content"] ?? "");
        await mkdir(dirname(filePath), { recursive: true });
        if (scope) {
          await scope.validateCanonicalPath(filePath, true);
          await writeScopedFile(filePath, content, true);
        } else {
          await writeFile(filePath, content, "utf-8");
        }
        return { ok: true, size: content.length };
      }
      case "patch": {
        const filePath = resolve(params["path"] as string);
        const search = String(params["search"] ?? "");
        const replace = String(params["replace"] ?? "");
        if (!search) throw new Error("Missing search text");
        const content = scope ? await readScopedFile(filePath) : await readFile(filePath, "utf-8");
        const index = content.indexOf(search);
        if (index === -1) return { matched: false };
        const next = content.slice(0, index) + replace + content.slice(index + search.length);
        if (scope) {
          await scope.validateCanonicalPath(filePath);
          await writeScopedFile(filePath, next, false);
        } else {
          await writeFile(filePath, next, "utf-8");
        }
        return { matched: true };
      }
      case "list": {
        const entries = await readdir(resolve(params["path"] as string), { withFileTypes: true });
        return entries.map((e) => (e.isDirectory() ? e.name + "/" : e.name));
      }
      case "exists": {
        try { await access(resolve(params["path"] as string)); return true; } catch { return false; }
      }
      case "mkdir": {
        await mkdir(resolve(params["path"] as string), { recursive: true });
        return { ok: true };
      }
      case "readdir": {
        const dirPath = resolve(params["path"] as string);
        const raw = await readdir(dirPath, { withFileTypes: true });
        return raw.map((d) => ({ name: d.name, path: join(dirPath, d.name), type: d.isDirectory() ? "dir" : "file" }));
      }
      case "search-project": {
        return runPrimaryProjectSearch({
          root: resolve(params["path"] as string),
          query: String(params["query"] ?? ""),
          mode: params["mode"] === "content" ? "content" : "files",
          limit: normalizeProjectSearchLimit(params["limit"], 50),
          includeIgnoredFiles: params["includeIgnoredFiles"] === true,
        });
      }
      case "git": {
        const cwd = resolve(params["cwd"] as string);
        const args = params["args"];
        if (typeof args !== "string" || !args) throw new Error("Missing git args");
        const { stdout, stderr } = await execAsync(`git ${args}`, {
          cwd, timeout: 60_000, maxBuffer: 10 * 1024 * 1024,
          env: { ...process.env, GIT_TERMINAL_PROMPT: "0" },
        });
        return { stdout, stderr };
      }
      case "gh": {
        const cwd = resolve(params["cwd"] as string);
        const args = params["args"];
        if (typeof args !== "string" || !args) throw new Error("Missing gh args");
        const { GH_TOKEN: _g, GITHUB_TOKEN: _gh, ...cleanEnv } = process.env;
        void _g; void _gh;
        const { stdout, stderr } = await execAsync(`gh ${args}`, {
          cwd, timeout: 60_000, maxBuffer: 10 * 1024 * 1024, env: cleanEnv,
        });
        return { stdout, stderr };
      }
      default:
        throw new Error(`Unsupported fs op: ${op}`);
    }
  }

  private async terminalChatArgs(
    tool: string,
    args: Record<string, unknown>,
    projectRoot?: string,
    scope?: PathGuard,
  ): Promise<Record<string, unknown>> {
    if (!scope || projectRoot !== scope.projectRoot) {
      throw new Error("Open terminal chat in this trusted folder before using its tools.");
    }
    if (typeof args !== "object" || Array.isArray(args)) {
      throw new Error("Invalid terminal chat tool arguments.");
    }

    let key: "path" | "cwd";
    let target: unknown;
    switch (tool) {
      case "terminal.run":
        key = "cwd";
        target = args["cwd"] ?? args["projectRoot"] ?? ".";
        break;
      case "search":
        key = "path";
        target = args["path"] ?? ".";
        break;
      case "read":
      case "file.read":
      case "file.list":
      case "file.stat":
      case "file.write":
      case "file.patch":
        key = "path";
        target = args["path"];
        break;
      default:
        throw new Error(`Unsupported tool in terminal chat: ${tool}`);
    }
    if (typeof target !== "string" || !target) {
      throw new Error(`Terminal chat requires a valid ${key}.`);
    }
    const path = await scope.validateCanonicalPath(target, tool === "file.write");
    return { ...args, [key]: path };
  }

  private async toolOp(
    tool: string,
    args: Record<string, unknown>,
    projectRoot?: string,
    backgroundId?: string,
    scope?: PathGuard,
  ): Promise<unknown> {
    switch (tool) {
      case "terminal.run":
      case "jait.terminal":
      case "execute":
        return this.runCommand(args, projectRoot, backgroundId);
      // Aliases: the simplified core tool names map to the same handlers as
      // their canonical dotted counterparts (see REMOTE_EXECUTABLE_TOOLS).
      case "read":
      case "file.read":
        return { ok: true, message: "File read", data: await this.fsOp("read", args, scope) };
      case "edit":
      case "file.write":
        return { ok: true, message: "File written", data: await this.fsOp("write", args, scope) };
      case "file.patch": {
        const result = await this.fsOp("patch", args, scope) as { matched?: boolean };
        return result.matched
          ? { ok: true, message: "File patched", data: result }
          : { ok: false, message: `Search string not found in ${String(args["path"] ?? "file")}` };
      }
      case "file.list":
        return { ok: true, message: "Directory listed", data: await this.fsOp("readdir", args) };
      case "file.stat":
        return { ok: true, message: "File stat", data: await this.fsOp("stat", args) };
      case "image.view": {
        // Read a file (typically an image) and return base64 for the gateway.
        const filePath = resolve(String(args["path"] ?? ""));
        const content = await readFile(filePath);
        return {
          ok: true,
          message: `Read ${content.length} bytes from ${filePath}`,
          data: { path: filePath, base64: content.toString("base64"), size: content.length },
        };
      }
      case "search":
      case "file.search":
        return runPrimarySearchTool(args, projectRoot, scope);
      case "os.query": {
        const os = await import("node:os");
        return {
          ok: true,
          message: "OS query",
          data: {
            platform: os.platform(),
            arch: os.arch(),
            hostname: os.hostname(),
            cpus: os.cpus().length,
            totalMemory: os.totalmem(),
            freeMemory: os.freemem(),
            uptime: os.uptime(),
            homedir: os.homedir(),
            tmpdir: os.tmpdir(),
          },
        };
      }
      default:
        throw new Error(`Unsupported tool on node: ${tool}`);
    }
  }

  private async runCommand(
    args: Record<string, unknown>,
    projectRoot?: string,
    backgroundId?: string,
  ): Promise<unknown> {
    const command = String(args["command"] ?? "");
    if (!command.trim()) throw new Error("Missing command");
    const timeout = Math.max(Number(args["timeout"]) || 30_000, 0);
    const cwd = resolve(String(args["cwd"] ?? args["projectRoot"] ?? projectRoot ?? process.cwd()));
    if (args["isBackground"] === true) {
      // Return as soon as the child is spawned, then push the result to the
      // gateway when it exits — the gateway correlates it by backgroundId and
      // wakes the waiting agent. Without an id (an older gateway) there is
      // nobody to report to, so say so rather than promising a notification.
      const child = exec(command, {
        cwd,
        maxBuffer: BACKGROUND_MAX_BUFFER_BYTES,
        env: { ...process.env, GIT_TERMINAL_PROMPT: "0" },
      });

      if (backgroundId) {
        let out = "";
        const append = (chunk: unknown): void => {
          out += String(chunk);
          // Only the tail is ever reported; don't buffer a whole build log.
          if (out.length > BACKGROUND_MAX_OUTPUT_CHARS * 2) {
            out = out.slice(-BACKGROUND_MAX_OUTPUT_CHARS);
          }
        };
        child.stdout?.on("data", append);
        child.stderr?.on("data", append);

        let reported = false;
        const report = (exitCode: number | null): void => {
          if (reported) return;
          reported = true;
          let output = out.trim();
          if (output.length > BACKGROUND_MAX_OUTPUT_CHARS) {
            output = "…(truncated)\n" + output.slice(-BACKGROUND_MAX_OUTPUT_CHARS);
          }
          this.send({
            type: "tool.background-complete",
            payload: { backgroundId, exitCode, output: output || "(no output)" },
          });
        };
        child.on("close", (code) => report(code));
        child.on("error", (err) => {
          append(`\n${errMsg(err)}`);
          report(null);
        });
      }

      return {
        ok: true,
        message: backgroundId
          ? "Background command started on node. You'll be notified automatically when it finishes — "
            + "end your turn and wait rather than polling."
          : "Background command started on node, but this gateway did not supply a completion id — "
            + "you will NOT be notified when it finishes, so check on it yourself.",
        data: {
          output: backgroundId
            ? "(background — running on node; you'll be notified on completion)"
            : "(background — running on node; no completion notification will be sent)",
          exitCode: null,
          timedOut: false,
          watched: Boolean(backgroundId),
        },
      };
    }

    try {
      const { stdout, stderr } = await execAsync(command, {
        cwd,
        timeout: timeout || undefined,
        maxBuffer: 10 * 1024 * 1024,
        env: { ...process.env, GIT_TERMINAL_PROMPT: "0" },
      });
      const output = [stdout, stderr].filter(Boolean).join(stderr ? "\n" : "").trim() || "(no output)";
      return {
        ok: true,
        message: "Command completed (exit code 0)",
        data: { output, exitCode: 0, timedOut: false },
      };
    } catch (err: unknown) {
      const failure = err as { stdout?: string; stderr?: string; code?: number | null; killed?: boolean };
      const output = [failure.stdout, failure.stderr].filter(Boolean).join(failure.stderr ? "\n" : "").trim() || errMsg(err);
      return {
        ok: false,
        message: failure.killed
          ? `Command timed out after ${timeout}ms`
          : `Command failed (exit code ${failure.code ?? "unknown"})`,
        data: { output, exitCode: failure.code ?? null, timedOut: Boolean(failure.killed) },
      };
    }
  }


}

function errMsg(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}
