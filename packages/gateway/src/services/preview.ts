import type { ChildProcessWithoutNullStreams } from "node:child_process";
import { readFile } from "node:fs/promises";
import type { SurfaceRegistry } from "../surfaces/registry.js";
import {
  BrowserSurface,
  type BrowserPerformanceMetrics,
  type BrowserPageSnapshot,
  type BrowserRuntimeEvent,
} from "../surfaces/browser.js";
import {
  createPreviewRunner,
  type PreviewRunner,
  type PreviewRunnerResult,
} from "./preview-runner.js";
import { browserWaitKey, sessionWaits } from "./session-waits.js";

export type PreviewStatus = "starting" | "ready" | "error" | "stopped";
export type PreviewMode = "local" | "docker" | "url";

export interface PreviewLogEntry {
  id: number;
  stream: "stdout" | "stderr" | "system";
  text: string;
  timestamp: string;
}

export interface PreviewSession {
  id: string;
  sessionId: string;
  projectRoot: string | null;
  mode: PreviewMode;
  status: PreviewStatus;
  target: string | null;
  command: string | null;
  port: number | null;
  url: string | null;
  browserId: string | null;
  sharedWithAgent: boolean;
  origin?: "agent";
  processId: number | null;
  containerId: string | null;
  logs: PreviewLogEntry[];
  browserEvents: BrowserRuntimeEvent[];
  metrics: BrowserPerformanceMetrics | null;
  remoteBrowser: PreviewRemoteBrowserSession | null;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface PreviewRemoteBrowserSession {
  containerName: string;
  novncUrl: string;
  vncPort: number;
  novncPort: number;
  startedAt: string;
}

export interface StartPreviewInput {
  sessionId: string;
  projectRoot?: string | null;
  target?: string | null;
  command?: string | null;
  port?: number | null;
  frameworkHint?: string | null;
  sharedWithAgent?: boolean;
  /** Tool-created previews start shared; existing user control always wins. */
  agentInitiated?: boolean;
}

interface InternalPreviewSession extends PreviewSession {
  browserUrl: string | null;
  process: ChildProcessWithoutNullStreams | null;
  runnerResult: PreviewRunnerResult | null;
  terminating: boolean;
}

const MAX_PREVIEW_LOGS = 400;

function nowIso(): string {
  return new Date().toISOString();
}

function pushBounded<T>(items: T[], next: T, max: number): void {
  items.push(next);
  if (items.length > max) items.splice(0, items.length - max);
}

function isAllowedPreviewHost(hostname: string): boolean {
  const host = hostname.trim().toLowerCase().replace(/^\[(.*)\]$/, "$1");
  if (!host) return false;
  if (["127.0.0.1", "localhost", "0.0.0.0", "::1"].includes(host)) return true;
  if (host.endsWith(".localhost")) return true;
  if (host === "host.docker.internal") return true;
  const ipv4Match = host.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  if (!ipv4Match) return false;
  const a = Number.parseInt(ipv4Match[1] ?? "", 10);
  const b = Number.parseInt(ipv4Match[2] ?? "", 10);
  if (![a, b].every((part) => Number.isFinite(part) && part >= 0 && part <= 255)) return false;
  if (a === 10) return true;
  if (a === 127) return true;
  if (a === 192 && b === 168) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  return false;
}

function normalizeTargetUrl(target: string): string | null {
  const trimmed = target.trim();
  if (!trimmed) return null;
  if (/^\d+$/.test(trimmed)) {
    return `http://127.0.0.1:${Number.parseInt(trimmed, 10)}/`;
  }
  const withScheme = /^[a-z]+:\/\//i.test(trimmed) ? trimmed : `http://${trimmed}`;
  try {
    const url = new URL(withScheme);
    if (!isAllowedPreviewHost(url.hostname)) return null;
    return url.toString();
  } catch {
    return null;
  }
}

function createLiveViewRemoteBrowser(
  liveView: { novncUrl: string; vncPort: number; websockifyPort: number },
): PreviewRemoteBrowserSession {
  return {
    containerName: "live-view",
    novncUrl: `/noVNC/vnc_lite.html?path=api/live-view/${liveView.websockifyPort}/websockify`,
    vncPort: liveView.vncPort,
    novncPort: liveView.websockifyPort,
    startedAt: nowIso(),
  };
}

export class PreviewService {
  private readonly sessions = new Map<string, InternalPreviewSession>();
  private nextLogId = 1;
  private readonly runner: PreviewRunner;
  private readonly restartingSessions = new Map<string, Promise<PreviewSession | null>>();
  private readonly startingSessions = new Map<string, Promise<PreviewSession>>();
  private devToolsRevisions = new Map<string, number>();
  private readonly controlLossListeners = new Set<(browserId: string) => void>();

  onBrowserControlLost(callback: (browserId: string) => void): () => void {
    this.controlLossListeners.add(callback);
    return () => this.controlLossListeners.delete(callback);
  }
  private _onSessionChanged: ((session: PreviewSession) => void) | null = null;

  constructor(private readonly surfaceRegistry: SurfaceRegistry) {
    this.runner = createPreviewRunner(false);
  }

  onSessionChanged(callback: (session: PreviewSession) => void): void {
    this._onSessionChanged = callback;
  }

  private notifyChanged(session: InternalPreviewSession): void {
    this._onSessionChanged?.(this.toPublicSession(session));
  }

  async start(input: StartPreviewInput, forceRestart = false): Promise<PreviewSession> {
    if (!input.sessionId) throw new Error("sessionId is required");
    const inFlight = this.startingSessions.get(input.sessionId);
    if (inFlight) {
      if (!forceRestart) return inFlight;
      await inFlight;
    }

    const existing = this.sessions.get(input.sessionId);
    if (!forceRestart && existing && this.canReuse(existing, input)) {
      if (input.sharedWithAgent !== undefined) {
        this.setSharedWithAgent(input.sessionId, input.sharedWithAgent);
      }
      return this.get(input.sessionId)!;
    }

    const sharedWithAgent = input.sharedWithAgent ?? existing?.sharedWithAgent ?? true;
    const startPromise = this.startFresh({ ...input, sharedWithAgent });
    this.startingSessions.set(input.sessionId, startPromise);
    try {
      return await startPromise;
    } finally {
      if (this.startingSessions.get(input.sessionId) === startPromise) {
        this.startingSessions.delete(input.sessionId);
      }
    }
  }

  private canReuse(session: InternalPreviewSession, input: StartPreviewInput): boolean {
    if (session.status !== "ready" || session.terminating || !session.browserId) return false;
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return false;
    if (session.process && (session.process.exitCode !== null || session.process.signalCode !== null)) return false;
    if (session.projectRoot !== (input.projectRoot?.trim() || null)) return false;
    if (session.target !== (input.target?.trim() || null)) return false;
    if (input.command?.trim() && session.command !== input.command.trim()) return false;
    if (input.port != null && session.port !== input.port) return false;
    return true;
  }

  private async startFresh(input: StartPreviewInput): Promise<PreviewSession> {
    await this.stop(input.sessionId);

    const createdAt = nowIso();
    const normalizedTarget = normalizeTargetUrl(input.target ?? "");
    const isLocal = Boolean(input.command?.trim()) || (!normalizedTarget && Boolean(input.projectRoot?.trim()));
    const session: InternalPreviewSession = {
      id: `preview-${input.sessionId}`,
      sessionId: input.sessionId,
      projectRoot: input.projectRoot?.trim() || null,
      mode: isLocal ? this.runner.mode : "url",
      status: "starting",
      target: input.target?.trim() || null,
      command: null,
      port: null,
      url: null,
      browserId: `preview-browser-${input.sessionId}`,
      sharedWithAgent: input.sharedWithAgent ?? false,
      processId: null,
      containerId: null,
      logs: [],
      browserEvents: [],
      metrics: null,
      remoteBrowser: null,
      lastError: null,
      createdAt,
      updatedAt: createdAt,
      browserUrl: null,
      process: null,
      runnerResult: null,
      terminating: false,
    };
    this.sessions.set(input.sessionId, session);
    this.appendLog(session, "system", "Starting preview session");

    try {
      if (session.mode !== "url") {
        if (!session.projectRoot) {
          throw new Error("projectRoot is required for managed project previews");
        }
        const result = await this.runner.start(
          {
            projectRoot: session.projectRoot,
            command: input.command?.trim() || null,
            port: input.port,
            target: input.target?.trim() || null,
            frameworkHint: input.frameworkHint?.trim() || null,
          },
          (stream, text) => this.appendLog(session, stream, text),
        );

        if (session.terminating) {
          await this.runner.stop(result).catch(() => {});
          return this.toPublicSession(session);
        }
        session.runnerResult = result;
        session.process = result.process;
        session.port = result.port;
        session.command = result.command;
        session.browserUrl = result.url;
        session.url = `/api/dev-proxy/${result.port}/`;
        session.processId = result.processId ?? null;
        session.containerId = result.containerId ?? null;

        // Listen for process exit
        if (result.process) {
          result.process.on("exit", (code, signal) => {
            if (session.status === "stopped" || session.status === "error" || session.terminating) return;
            session.updatedAt = nowIso();
            session.status = "error";
            const message = `Preview process exited (code=${code ?? "null"}, signal=${signal ?? "null"})`;
            session.lastError = message;
            this.appendLog(session, "stderr", message);
            this.notifyChanged(session);
          });
        }
      } else {
        session.browserUrl = normalizedTarget;
        if (!session.browserUrl) {
          throw new Error("A loopback target URL or port is required");
        }
        const targetPort = new URL(session.browserUrl).port;
        session.url = `/api/dev-proxy/${targetPort}/`;
      }

      await this.ensureBrowser(session);
      if (session.terminating) return this.toPublicSession(session);
      if (!session.remoteBrowser) {
        throw new Error("Preview browser did not expose a live VNC session");
      }
      session.url = session.remoteBrowser?.novncUrl ?? session.url;
      session.status = "ready";
      session.updatedAt = nowIso();
      this.appendLog(session, "system", `Preview ready at ${session.url}`);
      this.notifyChanged(session);
      return this.toPublicSession(session);
    } catch (error) {
      if (session.terminating) return this.toPublicSession(session);
      session.status = "error";
      session.lastError = error instanceof Error ? error.message : "Preview start failed";
      session.updatedAt = nowIso();
      this.appendLog(session, "stderr", session.lastError);
      if (session.runnerResult) {
        await this.runner.stop(session.runnerResult).catch(() => {});
        session.runnerResult = null;
        session.process = null;
        session.processId = null;
      }
      if (session.browserId) {
        await this.surfaceRegistry.stopSurface(session.browserId, "preview-failed").catch(() => {});
      }
      session.remoteBrowser = null;
      this.notifyChanged(session);
      return this.toPublicSession(session);
    }
  }

  /** Release an idle agent browser while retaining its last page for chat recovery. */
  async suspendIdleAgentBrowser(browserId: string): Promise<boolean> {
    const session = [...this.sessions.values()].find((item) => item.browserId === browserId && item.origin === "agent");
    const browser = this.surfaceRegistry.getSurface(browserId) as BrowserSurface | undefined;
    if (!session || session.terminating || !browser || browser.state !== "running") return false;
    const url = (await browser.inspect()).snapshot.url;
    if (!/^https?:\/\//i.test(url) || this.sessions.get(session.sessionId) !== session || session.terminating) return false;
    session.target = url;
    await this.surfaceRegistry.stopSurface(browserId, "browser idle timeout");
    if (this.sessions.get(session.sessionId) === session) {
      session.status = "stopped";
      session.url = null;
      session.remoteBrowser = null;
      this.notifyChanged(session);
    }
    return true;
  }

  async restart(sessionId: string): Promise<PreviewSession | null> {
    const pending = this.restartingSessions.get(sessionId);
    if (pending) return pending;
    const operation = this.restartSession(sessionId);
    this.restartingSessions.set(sessionId, operation);
    try { return await operation; }
    finally { if (this.restartingSessions.get(sessionId) === operation) this.restartingSessions.delete(sessionId); }
  }

  private async restartSession(sessionId: string): Promise<PreviewSession | null> {
    const existing = this.sessions.get(sessionId);
    if (!existing) return null;
    if (existing.origin === "agent") {
      const shared = existing.sharedWithAgent;
      const previous = existing.browserId ? this.surfaceRegistry.getSurface(existing.browserId) as BrowserSurface | undefined : undefined;
      const currentUrl = previous?.state === "running" ? (await previous.inspect()).snapshot.url : existing.target;
      // A stopped agent browser may never have navigated away from about:blank.
      // Recreate it as a blank browser so browser.open can inspect or navigate it.
      const recoverableUrl = currentUrl && /^https?:\/\//i.test(currentUrl) ? currentUrl : null;
      await this.stop(sessionId);
      const browser = await this.surfaceRegistry.startSurface("browser", existing.browserId!, { sessionId, projectRoot: existing.projectRoot ?? process.cwd(), requireLiveView: true }) as BrowserSurface;
      try {
        if (recoverableUrl) await browser.navigate(recoverableUrl);
        this.attachAgentBrowser(sessionId, browser, existing.projectRoot ?? undefined, shared);
      } catch (error) {
        await this.surfaceRegistry.stopSurface(browser.id, "browser-restart-failed").catch(() => {});
        throw error;
      }
      return this.get(sessionId);
    }
    return this.start({
      sessionId,
      projectRoot: existing.projectRoot,
      target: existing.target,
      command: existing.command,
      port: existing.port,
      sharedWithAgent: existing.sharedWithAgent,
    }, true);
  }

  /** Open the remembered page for a chat whose live browser was stopped, reusing a browser that still runs. */
  async reopen(sessionId: string, url: string, projectRoot: string | null): Promise<PreviewSession> {
    if (!/^https?:\/\//i.test(url)) throw new Error("Cannot reopen the browser without an HTTP/HTTPS page.");
    const current = this.get(sessionId);
    if (current?.status === "ready") return current;
    const id = `browser-${sessionId}`;
    // startSurface replaces a registered surface without stopping it, so reuse one that still runs.
    const running = this.surfaceRegistry.getSurface(id) as BrowserSurface | undefined;
    const reuse = running?.type === "browser" && running.state === "running";
    const browser = reuse ? running! : await this.surfaceRegistry.startSurface("browser", id, { sessionId, projectRoot: projectRoot ?? process.cwd(), requireLiveView: true }) as BrowserSurface;
    try {
      await browser.navigate(url);
      this.attachAgentBrowser(sessionId, browser, projectRoot ?? undefined, false);
    } catch (error) {
      if (!reuse) await this.surfaceRegistry.stopSurface(browser.id, "browser-reopen-failed").catch(() => {});
      throw error;
    }
    return this.get(sessionId)!;
  }

  async stop(sessionId: string): Promise<boolean> {
    const session = this.sessions.get(sessionId);
    if (!session) return false;

    session.terminating = true;
    if (session.browserId) {
      for (const listener of this.controlLossListeners) listener(session.browserId);
    }
    this.devToolsRevisions.set(sessionId, (this.devToolsRevisions.get(sessionId) ?? 0) + 1);

    if (session.runnerResult) {
      await this.runner.stop(session.runnerResult).catch(() => {});
    } else if (session.process && !session.process.killed) {
      session.process.kill("SIGTERM");
    }
    if (session.browserId) {
      await this.surfaceRegistry.stopSurface(session.browserId, "preview-stop").catch(() => {});
    }

    session.status = "stopped";
    session.updatedAt = nowIso();
    this.appendLog(session, "system", "Preview stopped");
    sessionWaits.clear(browserWaitKey(session.sessionId));
    this.notifyChanged(session);
    this.sessions.delete(sessionId);
    return true;
  }

  /** Agent-created browsers are visible in chat and use the same takeover boundary as previews. */
  attachAgentBrowser(sessionId: string, browser: BrowserSurface, projectRoot?: string, shared = true): void {
    if (browser.sessionId !== sessionId) throw new Error("This browser belongs to another chat.");
    const existing = this.sessions.get(sessionId);
    if (existing) {
      if (existing.browserId !== browser.id) throw new Error("This chat already has a linked browser.");
      // Never undo user takeover on the next tool call.
      if (existing.origin !== "agent" || existing.status === "ready" || existing.terminating) return;
    }
    const live = browser.getLiveViewInfo();
    const remote = live ? createLiveViewRemoteBrowser(live) : null;
    if (existing) {
      // The idle reaper leaves a stopped record behind. Relink it to the browser that runs now,
      // keeping the sharing choice the user made, so the chat shows the live view again.
      existing.status = "ready";
      existing.url = remote?.novncUrl ?? null;
      existing.remoteBrowser = remote;
      existing.updatedAt = nowIso();
      this.notifyChanged(existing);
      return;
    }
    const timestamp = nowIso();
    const session: InternalPreviewSession = {
      id: `preview-${sessionId}`, sessionId, projectRoot: projectRoot ?? null,
      mode: "url", origin: "agent", status: "ready", target: null, command: null, port: null,
      url: remote?.novncUrl ?? null, browserId: browser.id, sharedWithAgent: shared,
      processId: null, containerId: null, logs: [], browserEvents: [], metrics: null,
      remoteBrowser: remote, lastError: null, createdAt: timestamp, updatedAt: timestamp,
      browserUrl: null, process: null, runnerResult: null, terminating: false,
    };
    this.sessions.set(sessionId, session);
    this.notifyChanged(session);
  }

  get(sessionId: string): PreviewSession | null {
    const session = this.sessions.get(sessionId);
    if (!session) return null;
    const browser = session.browserId ? this.surfaceRegistry.getSurface(session.browserId) : null;
    if (session.status === "ready" && (!browser || browser.state !== "running")) {
      session.status = "stopped";
      session.url = null;
      session.remoteBrowser = null;
    }
    session.browserEvents = this.readBrowserEvents(session);
    return this.toPublicSession(session);
  }

  setSharedWithAgent(sessionId: string, shared: boolean): PreviewSession | null {
    const session = this.sessions.get(sessionId);
    if (!session) return null;
    if (session.sharedWithAgent !== shared) {
      session.sharedWithAgent = shared;
      if (!shared && session.browserId) {
        for (const listener of this.controlLossListeners) listener(session.browserId);
      }
      // Sharing back with the agent ends the takeover wait; a fresh takeover only
      // starts one once the agent actually tries to drive the browser.
      if (shared) sessionWaits.clear(browserWaitKey(session.sessionId));
      this.devToolsRevisions.set(sessionId, (this.devToolsRevisions.get(sessionId) ?? 0) + 1);
      session.updatedAt = nowIso();
      this.notifyChanged(session);
    }
    return this.toPublicSession(session);
  }

  getSessionByPreviewSessionId(sessionId: string) {
    const session = this.sessions.get(sessionId);
    if (!session) return null;
    return {
      id: session.id,
      sessionId: session.sessionId,
      origin: session.origin,
      browserId: session.browserId ?? undefined,
      controller: session.sharedWithAgent ? "agent" : "user",
      previewUrl: session.url ?? undefined,
      projectRoot: session.projectRoot ?? undefined,
      status: session.status,
    };
  }

  getSessionByBrowserId(browserId: string) {
    const session = [...this.sessions.values()].find((item) => item.browserId === browserId);
    return session ? this.getSessionByPreviewSessionId(session.sessionId) : null;
  }

  assertAgentControl(browserId?: string): void {
    if (!browserId) return;
    const session = [...this.sessions.values()].find((item) => item.browserId === browserId);
    if (session && !session.sharedWithAgent) {
      // The agent just lost the browser to the user, so the chat stops here until
      // they share control back. Reporting it turns into the chat-row reason.
      sessionWaits.raise({
        key: browserWaitKey(session.sessionId),
        kind: "browser",
        sessionId: session.sessionId,
        label: "Paused — you have browser control",
      });
      throw new Error("This preview is not shared with the agent. Use Share with agent in the chat browser card or preview tab to allow browser tools.");
    }
  }

  /** Owner navigation keeps the live browser, cookies and sharing state. */
  async navigate(sessionId: string, target: string): Promise<PreviewSession | null> {
    const session = this.sessions.get(sessionId);
    if (!session || session.status !== "ready" || session.terminating || !session.browserId) return null;
    const url = new URL(target);
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) {
      throw new Error("Enter an HTTP or HTTPS URL without credentials.");
    }
    // Managed previews keep their existing host restriction; agent browsers
    // retain the same web navigation capabilities as their native URL bar.
    if (session.origin !== "agent" && !normalizeTargetUrl(url.href)) {
      throw new Error("This preview only supports local or private-network targets.");
    }
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return null;
    const snapshot = await (surface as BrowserSurface).navigate(url.href);
    if (this.sessions.get(sessionId) !== session || session.terminating) return null;
    session.browserUrl = snapshot.url;
    session.updatedAt = nowIso();
    await this.refreshSessionCapture(sessionId);
    this.notifyChanged(session);
    return this.toPublicSession(session);
  }

  isDevToolsConnectionActive(sessionId: string, browserId: string, revision?: number): boolean {
    const session = this.sessions.get(sessionId);
    const surface = this.surfaceRegistry.getSurface(browserId);
    return !!session && session.status === "ready" && !session.terminating
      && !session.sharedWithAgent && session.browserId === browserId
      && (revision === undefined || revision === (this.devToolsRevisions.get(sessionId) ?? 0))
      && surface?.type === "browser" && surface.state === "running";
  }

  async getDevToolsConnection(sessionId: string): Promise<{ endpoint: string; targetId: string; browserId: string; revision: number } | null> {
    const session = this.sessions.get(sessionId);
    if (!session?.browserId || !this.isDevToolsConnectionActive(sessionId, session.browserId)) {
      throw new Error("Take control of a live browser to open Chrome DevTools.");
    }
    const browserId = session.browserId;
    const revision = this.devToolsRevisions.get(sessionId) ?? 0;
    const surface = this.surfaceRegistry.getSurface(browserId) as BrowserSurface;
    const connection = await surface.getDevToolsConnection();
    if (!connection || !this.isDevToolsConnectionActive(sessionId, browserId, revision)) return null;
    return { ...connection, browserId, revision };
  }

  async history(sessionId: string, direction: "back" | "forward"): Promise<PreviewSession | null> {
    const session = this.sessions.get(sessionId);
    if (!session || session.status !== "ready" || session.terminating || !session.browserId) return null;
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return null;
    const snapshot = await (surface as BrowserSurface).history(direction);
    if (this.sessions.get(sessionId) !== session || session.terminating) return null;
    session.browserUrl = snapshot.url;
    session.updatedAt = nowIso();
    await this.refreshSessionCapture(sessionId);
    this.notifyChanged(session);
    return this.toPublicSession(session);
  }

  /** Refresh the current page, preserving the browser and its cookies. */
  async reload(sessionId: string): Promise<PreviewSession | null> {
    const session = this.sessions.get(sessionId);
    if (!session || session.status !== "ready" || session.terminating || !session.browserId) return null;
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return null;
    const snapshot = await (surface as BrowserSurface).reload();
    if (this.sessions.get(sessionId) !== session || session.terminating) return null;
    session.browserUrl = snapshot.url;
    session.updatedAt = nowIso();
    await this.refreshSessionCapture(sessionId);
    this.notifyChanged(session);
    return this.toPublicSession(session);
  }

  async refreshBrowserUrls(hasSubscriber: (sessionId: string) => boolean): Promise<void> {
    await Promise.all([...this.sessions.values()].map(async session => {
      const { sessionId } = session;
      if (!session.browserId || session.status !== "ready" || session.terminating || !hasSubscriber(sessionId)) return;
      const surface = this.surfaceRegistry.getSurface(session.browserId);
      if (!surface || surface.state !== "running") {
        this.get(sessionId);
        this.notifyChanged(session);
        return;
      }
      if (surface.type !== "browser") return;
      const metrics = await (surface as BrowserSurface).getMetrics(AbortSignal.timeout(2500)).catch(() => null);
      if (!metrics || this.sessions.get(sessionId) !== session || session.status !== "ready" || session.terminating) return;
      if (metrics.url === session.metrics?.url) return;
      session.metrics = metrics;
      session.updatedAt = nowIso();
      this.notifyChanged(session);
    }));
  }

  async refreshSessionCapture(sessionId: string): Promise<PreviewSession | null> {
    const session = this.sessions.get(sessionId);
    if (!session) return null;
    if (this.get(sessionId)?.status === "stopped") return this.toPublicSession(session);
    const nextEvents = this.readBrowserEvents(session);
    const nextMetrics = await this.readBrowserMetrics(session).catch(() => session.metrics);
    const eventsChanged = nextEvents.length !== session.browserEvents.length
      || nextEvents[nextEvents.length - 1]?.id !== session.browserEvents[session.browserEvents.length - 1]?.id;
    const metricsChanged = nextMetrics?.sampledAt !== session.metrics?.sampledAt;
    session.browserEvents = nextEvents;
    session.metrics = nextMetrics;
    if (eventsChanged || metricsChanged) {
      session.updatedAt = nowIso();
    }
    return this.toPublicSession(session);
  }

  getLogs(sessionId: string, sinceId = 0): PreviewLogEntry[] {
    const session = this.sessions.get(sessionId);
    if (!session) return [];
    return session.logs.filter((entry) => entry.id > sinceId);
  }

  list(): PreviewSession[] {
    return [...this.sessions.values()].map((s) => this.get(s.sessionId)!).filter(Boolean);
  }

  async screenshot(sessionId: string): Promise<string | null> {
    const session = this.sessions.get(sessionId);
    if (!session?.browserId) return null;
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return null;
    const screenshot = await (surface as BrowserSurface).screenshot();
    if (!screenshot) return null;
    try {
      const bytes = await readFile(screenshot);
      return bytes.toString("base64");
    } catch {
      return screenshot;
    }
  }

  async snapshot(sessionId: string): Promise<string | null> {
    const session = this.sessions.get(sessionId);
    if (!session?.browserId) return null;
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return null;
    const browser = surface as BrowserSurface;
    return browser.describe();
  }

  async inspect(sessionId: string, selector?: string): Promise<{
    status: PreviewStatus;
    url: string | null;
    browserEvents: BrowserRuntimeEvent[];
    metrics: BrowserPerformanceMetrics | null;
    logs: PreviewLogEntry[];
    screenshot: string | null;
    page: BrowserPageSnapshot | null;
    snapshot: string | null;
    target?: import("../surfaces/browser.js").BrowserTargetDiagnostics | null;
  } | null> {
    const session = this.sessions.get(sessionId);
    if (!session) return null;

    const events = this.readBrowserEvents(session);
    const screenshotBase64 = await this.screenshot(sessionId).catch(() => null);
    const inspection = await this.inspectBrowserPage(session, selector).catch(() => null);

    return {
      status: session.status,
      url: session.url,
      browserEvents: events,
      metrics: await this.readBrowserMetrics(session).catch(() => session.metrics),
      logs: [...session.logs],
      screenshot: screenshotBase64,
      page: inspection?.snapshot ?? null,
      snapshot: inspection ? this.formatInspectionSnapshot(inspection.snapshot) : null,
      target: inspection?.target ?? null,
    };
  }

  async stopAll(): Promise<void> {
    const sessionIds = [...this.sessions.keys()];
    for (const sessionId of sessionIds) {
      await this.stop(sessionId);
    }
  }

  private async ensureBrowser(session: InternalPreviewSession): Promise<void> {
    const browserId = session.browserId!;
    await this.surfaceRegistry.stopSurface(browserId, "preview-refresh").catch(() => {});
    if (session.terminating) return;
    const started = await this.surfaceRegistry.startSurface("browser", browserId, {
      sessionId: session.sessionId,
      projectRoot: session.projectRoot ?? process.cwd(),
      requireLiveView: true,
    });
    if (session.terminating) {
      await this.surfaceRegistry.stopSurface(browserId, "preview-stop").catch(() => {});
      return;
    }
    if (started.type !== "browser") {
      throw new Error("Preview browser surface failed to start");
    }
    const browser = started as BrowserSurface;
    await browser.navigate(session.browserUrl!);
    if (session.terminating) {
      await this.surfaceRegistry.stopSurface(browserId, "preview-stop").catch(() => {});
      return;
    }
    session.browserEvents = browser.getEvents();
    session.metrics = await browser.getMetrics().catch(() => null);

    const liveView = this.readLiveView(session, browser);
    if (liveView) {
      session.remoteBrowser = createLiveViewRemoteBrowser(liveView);
    }
  }

  private readLiveView(
    session: InternalPreviewSession,
    surfaceOverride?: BrowserSurface,
  ): { novncUrl: string; vncPort: number; websockifyPort: number } | null {
    const surface = surfaceOverride
      ?? (session.browserId ? this.surfaceRegistry.getSurface(session.browserId) : null);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return null;
    return typeof (surface as BrowserSurface).getLiveViewInfo === "function"
      ? (surface as BrowserSurface).getLiveViewInfo()
      : null;
  }

  private readBrowserEvents(session: InternalPreviewSession): BrowserRuntimeEvent[] {
    if (!session.browserId) return [];
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return session.browserEvents;
    return (surface as BrowserSurface).getEvents();
  }

  private async inspectBrowserPage(
    session: InternalPreviewSession,
    selector?: string,
  ): Promise<{ snapshot: BrowserPageSnapshot; target?: import("../surfaces/browser.js").BrowserTargetDiagnostics } | null> {
    if (!session.browserId) return null;
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return null;
    return (surface as BrowserSurface).inspect(selector);
  }

  private async readBrowserMetrics(session: InternalPreviewSession): Promise<BrowserPerformanceMetrics | null> {
    if (!session.browserId) return null;
    const surface = this.surfaceRegistry.getSurface(session.browserId);
    if (!surface || surface.type !== "browser" || surface.state !== "running") return session.metrics;
    return (surface as BrowserSurface).getMetrics();
  }

  private formatInspectionSnapshot(snapshot: BrowserPageSnapshot): string {
    const lines = [
      `URL: ${snapshot.url}`,
      `Title: ${snapshot.title || "(untitled)"}`,
      snapshot.activeElement
        ? `Active element: ${[
          snapshot.activeElement.role ?? snapshot.activeElement.tagName ?? "element",
          snapshot.activeElement.name,
          snapshot.activeElement.selector,
        ].filter(Boolean).join(" - ")}`
        : "Active element: (none)",
      snapshot.dialogs?.length
        ? `Dialogs: ${snapshot.dialogs.map((dialog) => dialog.title || dialog.name || dialog.selector || dialog.role || "dialog").join(", ")}`
        : "Dialogs: (none)",
      "",
      "Text:",
      snapshot.text.trim() || "(no textual content)",
    ];
    return lines.join("\n").trim();
  }

  private appendLog(
    session: InternalPreviewSession,
    stream: "stdout" | "stderr" | "system",
    text: string,
  ): void {
    const normalized = text.replace(/\r/g, "").split("\n").map((line) => line.trimEnd()).filter(Boolean);
    if (normalized.length === 0) return;
    for (const line of normalized) {
      pushBounded(session.logs, {
        id: this.nextLogId++,
        stream,
        text: line,
        timestamp: nowIso(),
      }, MAX_PREVIEW_LOGS);
    }
    session.updatedAt = nowIso();
  }

  private toPublicSession(session: InternalPreviewSession): PreviewSession {
    return {
      id: session.id,
      sessionId: session.sessionId,
      projectRoot: session.projectRoot,
      mode: session.mode,
      status: session.status,
      target: session.target,
      command: session.command,
      port: session.port,
      url: session.url,
      browserId: session.browserId,
      sharedWithAgent: session.sharedWithAgent,
      origin: session.origin,
      processId: session.processId,
      containerId: session.containerId,
      logs: [...session.logs],
      browserEvents: [...session.browserEvents],
      metrics: session.metrics ? { ...session.metrics } : null,
      remoteBrowser: session.remoteBrowser ? { ...session.remoteBrowser } : null,
      lastError: session.lastError,
      createdAt: session.createdAt,
      updatedAt: session.updatedAt,
    };
  }
}
