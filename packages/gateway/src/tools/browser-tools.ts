import { BrowserProfileRequest, browserProfiles, profileChanges, ProfileConflict } from "../services/browser-profiles.js";
import type { ConsentManager } from "../security/consent-manager.js";
import { z } from "zod";
import { StagehandBrowserIntelligence, extractionFieldsSchema, type BrowserIntelligence } from "../services/browser-intelligence.js";
import { chooseFastClickTarget } from "../services/browser-fast-click.js";
import { randomUUID } from "node:crypto";
import { mkdir, readFile, writeFile, realpath, mkdtemp, rm, stat, chmod, open as openFile } from "node:fs/promises";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { relative, sep } from "node:path";
import { resolve, win32 } from "node:path";
import type { WsControlPlane } from "../ws.js";
import { parseJaitBackendInstances, type JaitBackend } from "@jait/shared";
import type { SurfaceRegistry } from "../surfaces/registry.js";
import { BrowserSurface, describeBrowserSnapshot, type BrowserClickGuard, type BrowserNetworkQuery, type BrowserPageSnapshot, type BrowserTargetDiagnostics } from "../surfaces/browser.js";
import { SSRFGuard } from "../security/ssrf-guard.js";
import { SandboxManager, type SandboxMountMode } from "../security/sandbox-manager.js";
// PreviewService provides the sharing boundary for managed browser sessions.
type BrowserCollaborationService = {
  getSessionByPreviewSessionId(id: string): BrowserSessionRecord | null;
  getSessionByBrowserId(id: string): BrowserSessionRecord | null;
  assertAgentControl(id?: string): void;
  restart?(sessionId: string): Promise<unknown>;
  attachAgentBrowser?(sessionId: string, browser: BrowserSurface, projectRoot?: string): void;
  onBrowserControlLost?(callback: (browserId: string) => void): () => void;
};
type BrowserSessionRecord = {
  id: string;
  sessionId?: string;
  browserId?: string;
  controller: string;
  secretSafe?: boolean;
  previewUrl?: string;
  targetUrl?: string;
  projectRoot?: string;
  name?: string;
  origin?: string;
  mode?: string;
  status?: string;
};
import type { ToolContext, ToolDefinition, ToolResult } from "./contracts.js";

interface BrowserNavigateInput {
  url: string;
  browserId?: string;
}

interface BrowserSnapshotInput {
  browserId?: string;
  maxElements?: number;
}

interface BrowserEvalInput {
  expression: string;
  timeoutMs?: number;
  browserId?: string;
}

interface BrowserNetworkInput {
  limit?: number;
  bodyLimit?: number;
  sinceSeq?: number;
  urlIncludes?: string;
  urlRegex?: string;
  method?: string;
  statusAtLeast?: number;
  includeHeaders?: boolean;
  includeBodies?: boolean;
  clear?: boolean;
  browserId?: string;
}

interface BrowserOpenInput extends BrowserInspectInput {
  url?: string;
}

interface BrowserInspectInput {
  selector?: string;
  browserId?: string;
}

interface BrowserClickInput {
  selector?: string;
  target?: string;
  expected?: string;
  browserId?: string;
}

interface BrowserTypeInput {
  expected?: string;
  selector: string;
  text: string;
  browserId?: string;
}

interface BrowserScrollInput {
  x: number;
  y: number;
  browserId?: string;
}

interface BrowserSelectInput {
  expected?: string;
  selector: string;
  value: string;
  browserId?: string;
}

interface BrowserWaitInput {
  selector?: string;
  durationMs?: number;
  timeoutMs?: number;
  browserId?: string;
}

interface BrowserScreenshotInput {
  path?: string;
  browserId?: string;
}



interface BrowserSandboxStartInput {
  novncPort?: number;
  vncPort?: number;
  mountMode?: SandboxMountMode;
}
interface WebFetchInput {
  url: string;
  method?: string;
  body?: string;
  headers?: Record<string, string>;
  timeoutMs?: number;
  maxBytes?: number;
  ignoreTlsErrors?: boolean;
}

interface WebSearchInput {
  query: string;
  provider?: "auto" | "openai" | "brave" | "perplexity" | "grok" | "gemini" | "kimi";
  limit?: number;
}

type FetchWithTlsInit = RequestInit & {
  tls?: { rejectUnauthorized?: boolean };
};

const DEFAULT_BROWSER_ID = "browser-default";
const browserStarts = new WeakMap<SurfaceRegistry, Map<string, ReturnType<SurfaceRegistry["startSurface"]>>>();
const DEFAULT_OPENAI_BASE_URL = "https://api.openai.com/v1";
const DEFAULT_OPENAI_WEB_SEARCH_MODEL = "gpt-5";
const DEFAULT_PERPLEXITY_MODEL = "sonar-pro";
const DEFAULT_PERPLEXITY_OPENROUTER_MODEL = "perplexity/sonar-pro";
const DEFAULT_GROK_MODEL = "grok-4-1212";
const DEFAULT_GEMINI_MODEL = "gemini-2.0-flash";
const DEFAULT_KIMI_BASE_URL = "https://api.moonshot.ai/v1";
const DEFAULT_KIMI_MODEL = "moonshot-v1-128k";

type WebSearchProvider = NonNullable<WebSearchInput["provider"]>;
type ResolvedWebSearchProvider = Exclude<WebSearchProvider, "auto">;

function resolveActivePreviewSession(
  collaboration: BrowserCollaborationService | undefined,
  context: ToolContext,
): BrowserSessionRecord | null {
  const sessionId = context.sessionId?.trim();
  if (!sessionId || !collaboration) return null;
  const getter = (collaboration as Partial<BrowserCollaborationService>).getSessionByPreviewSessionId;
  if (typeof getter !== "function") return null;
  return getter.call(collaboration, sessionId);
}

function assertPreviewBrowserSelection(
  previewSession: BrowserSessionRecord | null,
  browserId?: string,
): void {
  if (!previewSession) return;
  const previewBrowserId = previewSession.browserId?.trim();
  if (!previewBrowserId) {
    throw new Error("The active preview session is missing its linked browser. Restart the preview and try again.");
  }
  if (browserId && browserId !== previewBrowserId) {
    throw new Error(
      `An active preview is linked to this session. Use the visible preview browser '${previewBrowserId}' instead of '${browserId}'.`,
    );
  }
}

async function ensureBrowserSurface(
  registry: SurfaceRegistry,
  context: ToolContext,
  browserId?: string,
  collaboration?: BrowserCollaborationService,
  allowStart = false,
  requireLiveView = false,
  setupProfile?: BrowserProfileRequest,
): Promise<BrowserSurface> {
  const previewSession = resolveActivePreviewSession(collaboration, context);
  assertPreviewBrowserSelection(previewSession, browserId);

  if (setupProfile) {
    const existing = browserId && registry.getSurface(browserId);
    if (!browserId || previewSession || (existing && existing.state !== "error") || browserStarts.get(registry)?.has(browserId)) {
      throw new ProfileConflict("Close the current chat browser before configuring another profile.");
    }
  }
  if (previewSession?.browserId) {
    let preview = registry.getSurface(previewSession.browserId);
    if (allowStart && previewSession.origin === "agent" && context.sessionId &&
        (preview?.type !== "browser" || preview.state !== "running") && collaboration?.restart) {
      collaboration.assertAgentControl(previewSession.browserId);
      await collaboration.restart(context.sessionId);
      preview = registry.getSurface(previewSession.browserId);
    }
    if (preview?.type === "browser" && preview.state === "running") {
      if (requireLiveView && !(preview as BrowserSurface).getLiveViewInfo()) throw new Error("The browser did not expose a live view.");
      return preview as BrowserSurface;
    }
    throw new Error(
      `The visible preview browser '${previewSession.browserId}' is not running. Restart the preview before using browser tools.`,
    );
  }

  const id = browserId ?? (context.sessionId ? `browser-${context.sessionId}` : DEFAULT_BROWSER_ID);
  let surface = registry.getSurface(id);
  if (surface?.sessionId && surface.sessionId !== context.sessionId) {
    throw new Error("This browser belongs to another chat. Open a browser in the current chat.");
  }
  if (surface?.type !== "browser" || surface.state !== "running") {
    if (!allowStart) throw new Error("No browser is open for this chat. Use browser.open with a URL first.");
    let pending = browserStarts.get(registry);
    if (!pending) { pending = new Map(); browserStarts.set(registry, pending); }
    let starting = pending.get(id);
    if (!starting) {
      starting = registry.startSurface("browser", id, {
        ...(context.userId ? { browserProfile: setupProfile ?? new BrowserProfileRequest(context.userId, "agents") } : {}),
        sessionId: context.sessionId, projectRoot: context.projectRoot, userId: context.userId,
        ...(requireLiveView ? { requireLiveView: true } : {}),
      });
      pending.set(id, starting);
    }
    try { surface = await starting; }
    finally { if (pending.get(id) === starting) pending.delete(id); }
  }
  if (surface.type !== "browser") throw new Error(`Surface '${id}' is not a browser surface`);
  if (requireLiveView && !(surface as BrowserSurface).getLiveViewInfo()) throw new Error("The browser did not expose a live view.");
  if (context.sessionId) collaboration?.attachAgentBrowser?.(context.sessionId, surface as BrowserSurface, context.projectRoot);
  collaboration?.assertAgentControl(surface.id);
  return surface as BrowserSurface;
}

function resolveBrowserSessionMetadata(
  collaboration: BrowserCollaborationService | undefined,
  browserId: string,
): BrowserSessionRecord | null {
  if (!collaboration) return null;
  return collaboration.getSessionByBrowserId(browserId);
}

function isSecretSafeSession(session: BrowserSessionRecord | null): boolean {
  return Boolean(session?.secretSafe);
}

function redactBrowserCapturePayload(
  payload: Record<string, unknown>,
  session: BrowserSessionRecord | null,
): Record<string, unknown> {
  if (!isSecretSafeSession(session)) return payload;
  return {
    ...payload,
    textPreview: "",
    documentUrl: undefined,
    documentTimeOrigin: undefined,
    scrollPosition: undefined,
    interactiveElements: [],
    visualContent: undefined,
    activeElement: null,
    dialogs: [],
    obstruction: null,
    target: null,
    captureSuppressed: true,
    suppressionReason: "Browser capture is suppressed while the session is marked secret-safe.",
  };
}

function buildSnapshotPayload(
  browserId: string,
  snapshot: BrowserPageSnapshot,
  session: BrowserSessionRecord | null,
  target?: BrowserTargetDiagnostics,
  maxElements = 10,
): Record<string, unknown> {
  return redactBrowserCapturePayload({
    browserId,
    url: snapshot.url,
    title: snapshot.title,
    documentUrl: snapshot.documentUrl,
    documentTimeOrigin: snapshot.documentTimeOrigin,
    scrollPosition: snapshot.scrollPosition,
    textPreview: snapshot.text.slice(0, 500),
    interactiveElements: snapshot.elements.slice(0, maxElements),
    visualContent: snapshot.visualContent,
    activeElement: snapshot.activeElement ?? null,
    dialogs: snapshot.dialogs ?? [],
    obstruction: snapshot.obstruction ?? null,
    target: target ?? null,
    controller: session?.controller ?? null,
    secretSafe: session?.secretSafe ?? null,
    browserSession: session,
  }, session);
}

export function createBrowserNavigateTool(
  registry: SurfaceRegistry,
  collaboration?: BrowserCollaborationService,
  requireLiveView = false,
): ToolDefinition<BrowserNavigateInput> {
  return {
    name: "browser.navigate",
    description: "Open a URL in the live browser displayed in this chat and return a page summary. When a preview is active, automatically targets the preview browser.",
    tier: "standard",
    category: "browser",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        url: { type: "string", description: "HTTP/HTTPS URL to open" },
        browserId: { type: "string", description: "Optional browser surface ID" },
      },
      required: ["url"],
    },
    async execute(input, context): Promise<ToolResult> {
      if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
      const url = typeof input.url === "string" ? input.url.trim() : "";
      try {
        const parsed = new URL(url);
        if (parsed.protocol !== "http:" && parsed.protocol !== "https:") throw new Error();
      } catch {
        return { ok: false, message: "A valid HTTP or HTTPS URL is required to open the browser." };
      }
      const previewSession = resolveActivePreviewSession(collaboration, context);
      assertPreviewBrowserSelection(previewSession, input.browserId);
      collaboration?.assertAgentControl(previewSession?.browserId ?? input.browserId);
      const surface = await ensureBrowserSurface(registry, context, input.browserId, collaboration, true, requireLiveView || Boolean(context.sessionId && collaboration));
      const snapshot = await surface.navigate(url, context.signal);
      const session = resolveBrowserSessionMetadata(collaboration, surface.id);
      return {
        ok: true,
        message: `Navigated to ${snapshot.url}`,
        data: buildSnapshotPayload(surface.id, snapshot, session),
      };
    },
  };
}

const setupPages = {
  extensions: "chrome://extensions/",
  settings: "chrome://settings/",
  store: "https://chromewebstore.google.com/category/extensions",
};
const agentProfileAction = z.discriminatedUnion("action", [
  z.object({ action: z.literal("list") }).strict(),
  z.object({ action: z.literal("configure"), id: z.string().uuid(), page: z.enum(["extensions", "settings", "store"]).default("extensions") }).strict(),
  ...profileChanges,
]);

export function createBrowserProfilesTool(
  registry: SurfaceRegistry,
  collaboration?: BrowserCollaborationService,
  consent?: Pick<ConsentManager, "requestConsent">,
): ToolDefinition {
  const configured = new WeakMap<BrowserSurface, BrowserProfileRequest>();
  return {
    name: "browser.profiles", page: "settings", tier: "standard", category: "browser", source: "builtin",
    description: "List, create, rename or select persistent Chromium profiles for agents and Teams. Configure a profile in the visible chat browser with approval, without changing defaults. Use browser tools to adjust settings or install extensions, browser.handoff for sign-in or native prompts, then browser.close to release it. Never request vault secrets. Private Settings sessions are inaccessible.",
    parameters: {
      type: "object", required: ["action"],
      properties: {
        action: { type: "string", enum: ["list", "create", "rename", "select", "configure"] },
        id: { type: ["string", "null"], description: "Profile ID from list. For select, null restores fresh browsers." },
        name: { type: "string", description: "Name for create or rename." },
        target: { type: "string", enum: ["agents", "teams"], description: "Default to change with select." },
        page: { type: "string", enum: ["extensions", "settings", "store"], description: "Page for configure. Defaults to extensions." },
      },
    },
    async execute(input, context) {
      const owner = context.userId;
      if (!owner || !context.sessionId?.trim() || context.requestedBy === "scheduler" || context.signal?.aborted) {
        return { ok: false, message: "Browser profiles require an active signed-in chat." };
      }
      const parsed = agentProfileAction.safeParse(input);
      if (!parsed.success) {
        return { ok: false, message: "Invalid browser profile action or arguments." };
      }
      const change = parsed.data;
      const inventory = () => {
        const state = browserProfiles.read(owner);
        return { ...state, profiles: state.profiles.map(p => ({ ...p, busy: browserProfiles.busy(owner, p.id) })) };
      };
      const state = inventory();
      if (change.action === "list") return { ok: true, message: "Browser profiles", data: state };
      const profile = state.profiles.find(p => "id" in change && p.id === change.id);
      if ("id" in change && change.id && !profile) return { ok: false, message: "Profile not found." };
      if (!consent) return { ok: false, message: "Interactive approval is unavailable." };
      const browserId = `browser-${context.sessionId}`;
      const current = registry.getSurface(browserId) as BrowserSurface | undefined;
      const previous = current && configured.get(current);
      const reuse = change.action === "configure" && current?.state === "running" && previous?.owner === owner && previous.profileId === change.id;
      if (change.action === "configure") {
        if (!collaboration?.attachAgentBrowser) return { ok: false, message: "A visible chat browser is required." };
        if (!reuse && profile?.busy) return { ok: false, message: "This profile is busy. Finish private setup or close its browser first." };
        if (!reuse && (resolveActivePreviewSession(collaboration, context) || (current && current.state !== "error"))) {
          return { ok: false, message: "Close the existing chat browser before configuring this profile." };
        }
        collaboration.assertAgentControl(browserId);
      }
      const summary = change.action === "configure"
        ? `Let this chat control “${profile?.name}” including saved sign-ins and extensions until the browser closes?`
        : change.action === "select" ? `Use ${profile ? `“${profile.name}” with its saved sign-ins` : "a fresh browser"} for future ${change.target} sessions?`
        : change.action === "create" ? `Create browser profile “${change.name}”?` : `Rename “${profile?.name}” to “${change.name}”?`;
      const decision = await consent.requestConsent({
        actionId: context.actionId, toolName: "browser.profiles", summary, preview: { ...change, profile: profile?.name },
        risk: "high", policy: { consentLevel: "dangerous", description: summary, knownTool: true, source: "profile" },
        sessionId: context.consentSessionId ?? context.sessionId, signal: context.signal,
      });
      if (!decision.approved || !["click", "voice"].includes(decision.decidedVia) || context.signal?.aborted) {
        return { ok: false, message: "Browser profile action was not approved." };
      }
      try {
        if (change.action !== "configure") {
          browserProfiles.update(owner, change);
          return { ok: true, message: "Browser profiles updated.", data: inventory() };
        }
        if (!collaboration) throw new ProfileConflict("Chat browser unavailable.");
        const request = new BrowserProfileRequest(owner, "agents", change.id);
        const browser = reuse ? current : await ensureBrowserSurface(registry, context, browserId, collaboration, true, true, request);
        if (!browser || browser !== registry.getSurface(browserId) || browser.state !== "running" || browser.sessionId !== context.sessionId) {
          return { ok: false, message: "The chat browser changed. Try again." };
        }
        configured.set(browser, request);
        const lost = new AbortController();
        const unsubscribe = collaboration.onBrowserControlLost?.(id => { if (id === browserId) lost.abort(); });
        const signal = context.signal ? AbortSignal.any([context.signal, lost.signal]) : lost.signal;
        try {
          collaboration.assertAgentControl(browserId);
          signal.throwIfAborted();
          const snapshot = await browser.navigate(setupPages[change.page], signal);
          signal.throwIfAborted();
          collaboration.assertAgentControl(browserId);
          return { ok: true, message: "Profile open in the chat browser. Close it when finished.",
            data: buildSnapshotPayload(browserId, snapshot, resolveBrowserSessionMetadata(collaboration, browserId)) };
        } finally { unsubscribe?.(); }
      } catch (error) {
        if (error instanceof ProfileConflict) return { ok: false, message: error.message };
        throw error;
      }
    },
  };
}

export function createBrowserOpenTool(
  registry: SurfaceRegistry,
  collaboration?: BrowserCollaborationService,
): ToolDefinition<BrowserOpenInput> {
  const navigate = createBrowserNavigateTool(registry, collaboration, true);
  const inspect = createBrowserInspectTool(registry, collaboration, true);
  return {
    ...inspect,
    name: "browser.open",
    description: "Open or inspect the live browser for this chat. With a URL, navigate to that HTTP/HTTPS page and return its summary. Without a URL, inspect the current page without navigating; automatically starts a live browser if none exists. Optionally diagnose a CSS selector. Reuses the chat's visible browser. For project previews, start the project server before opening its URL.",
    parameters: {
      type: "object",
      properties: {
        url: { type: "string", description: "Optional HTTP/HTTPS URL to open. Omit to inspect the current page without navigating." },
        selector: { type: "string", description: "Optional CSS selector to diagnose on the current or newly opened page" },
        browserId: { type: "string", description: "Optional browser surface ID" },
      },
    },
    discovery: {
      aliases: ["browser", "preview", "browser inspect", "inspect page", "browser startup", "start browser session", "initial browser URL"],
      capabilities: ["open URL", "inspect page", "diagnose selector", "initialize browser session", "live browser", "web browsing", "project preview"],
      priority: 12,
    },
    async execute(input, context) {
      if (!context.sessionId?.trim()) return { ok: false, message: "A valid chat session is required to open a browser." };
      if (input.url !== undefined) {
        const result = await navigate.execute({ url: input.url, browserId: input.browserId }, context);
        if (!result.ok || !input.selector) return result;
      }
      return inspect.execute(input, context);
    },
  };
}

export function createBrowserSnapshotTool(
  registry: SurfaceRegistry,
  collaboration?: BrowserCollaborationService,
): ToolDefinition<BrowserSnapshotInput> {
  return {
    name: "browser.snapshot",
    description: "Return a structured textual browser snapshot for the current page. When a preview is active, automatically targets the preview browser.",
    tier: "standard",
    category: "browser",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        browserId: { type: "string", description: "Optional browser surface ID" },
        maxElements: { type: "number", description: "Maximum listed controls, 1–30 (default 10)." },
      },
    },
    async execute(input, context): Promise<ToolResult> {
      if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
      const previewSession = resolveActivePreviewSession(collaboration, context);
      assertPreviewBrowserSelection(previewSession, input.browserId);
      collaboration?.assertAgentControl(previewSession?.browserId ?? input.browserId);
      const surface = await ensureBrowserSurface(registry, context, input.browserId, collaboration);
      const maxElements = z.number().int().min(1).max(30).default(10).parse(input.maxElements);
      const snapshot = await surface.capturePageSnapshot(context.signal);
      collaboration?.assertAgentControl(surface.id);
      const session = resolveBrowserSessionMetadata(collaboration, surface.id);
      return {
        ok: true,
        message: isSecretSafeSession(session)
          ? "Browser snapshot suppressed because the session is marked secret-safe"
          : "Browser snapshot captured",
        data: {
          snapshot: isSecretSafeSession(session)
            ? "Browser capture is suppressed while the session is marked secret-safe."
            : describeBrowserSnapshot(snapshot),
          ...buildSnapshotPayload(surface.id, snapshot, session, undefined, maxElements),
        },
      };
    },
  };
}

export function createBrowserInspectTool(
  registry: SurfaceRegistry,
  collaboration?: BrowserCollaborationService,
  allowStart = false,
): ToolDefinition<BrowserInspectInput> {
  return {
    name: "browser.inspect",
    description: "Inspect the current browser page and optionally diagnose a target selector. When a preview is active, automatically targets the preview browser.",
    tier: "standard",
    category: "browser",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        selector: { type: "string", description: "Optional CSS selector to diagnose" },
        browserId: { type: "string", description: "Optional browser surface ID" },
      },
    },
    async execute(input, context): Promise<ToolResult> {
      if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
      const previewSession = resolveActivePreviewSession(collaboration, context);
      assertPreviewBrowserSelection(previewSession, input.browserId);
      collaboration?.assertAgentControl(previewSession?.browserId ?? input.browserId);
      const surface = await ensureBrowserSurface(registry, context, input.browserId, collaboration, allowStart, allowStart);
      const inspection = await surface.inspect(input.selector, context.signal);
      const session = resolveBrowserSessionMetadata(collaboration, surface.id);
      return {
        ok: true,
        message: isSecretSafeSession(session)
          ? "Browser inspection suppressed because the session is marked secret-safe"
          : input.selector
            ? `Browser inspection captured for ${input.selector}`
            : "Browser inspection captured",
        data: buildSnapshotPayload(surface.id, inspection.snapshot, session, inspection.target),
      };
    },
  };
}

function makeActionTool<TInput>(
  registry: SurfaceRegistry,
  collaboration: BrowserCollaborationService | undefined,
  name: string,
  description: string,
  properties: Record<string, { type: string; description: string }>,
  required: string[],
  action: (surface: BrowserSurface, input: TInput, signal: AbortSignal | undefined, context: ToolContext) => Promise<unknown>,
): ToolDefinition<TInput> {
  return {
    name,
    description,
    tier: "standard",
    category: "browser",
    source: "builtin",
    parameters: { type: "object", properties, required },
    async execute(input: TInput, context: ToolContext): Promise<ToolResult> {
      if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
      const browserId = typeof input === "object" && input !== null && "browserId" in input
        ? String((input as { browserId?: string }).browserId ?? "") || undefined
        : undefined;
      const previewSession = resolveActivePreviewSession(collaboration, context);
      assertPreviewBrowserSelection(previewSession, browserId);
      collaboration?.assertAgentControl(previewSession?.browserId ?? browserId);
      const surface = await ensureBrowserSurface(registry, context, browserId, collaboration);
      let result: unknown;
      try {
        result = await action(surface, input, context.signal, context);
      } catch (error) {
        if ((name === "browser.click" || name === "browser.type") && context.browserTaskRecoverStale === true && error instanceof Error && "code" in error && error.code === "BROWSER_STALE_TARGET") {
          return { ok: false, message: error.message, data: { code: "BROWSER_STALE_TARGET", actionDispatched: false } };
        }
        throw error;
      }
      // Return a page snapshot after every action so agents can verify the
      // result without a separate browser.snapshot / browser.inspect call.
      let snapshot: BrowserPageSnapshot | undefined;
      try {
        collaboration?.assertAgentControl(surface.id);
        if (!isSecretSafeSession(resolveBrowserSessionMetadata(collaboration, surface.id))) {
          snapshot = await surface.capturePageSnapshot(context.signal);
          collaboration?.assertAgentControl(surface.id);
        }
      } catch { snapshot = undefined; }
      const session = resolveBrowserSessionMetadata(collaboration, surface.id);
      const payload = snapshot
        ? buildSnapshotPayload(surface.id, snapshot, session, undefined, context.browserTaskSnapshotElements)
        : redactBrowserCapturePayload({ browserId: surface.id }, session);
      return {
        ok: true,
        message: `${name} executed`,
        data: { ...payload, actionResult: isSecretSafeSession(session) ? { captureSuppressed: true } : result },
      };
    },
  };
}


type BrowserRecordingFormat = "mp4" | "gif";

interface BrowserRecording {
  userId: string | undefined;
  projectRoot: string;
  output: string;
  format: BrowserRecordingFormat;
  stopped: boolean;
  revoked: boolean;
  frames: number;
  unsubscribe: () => void;
  done: Promise<void>;
  error?: string;
}

const browserRecordings = new WeakMap<SurfaceRegistry, Map<string, BrowserRecording>>();
const runEncoder = promisify(execFile);
const browserRecordingStarts = new WeakMap<SurfaceRegistry, Set<string>>();

/** Record only the current chat's shared browser, with a bounded lifetime and frame rate. */
export function createBrowserRecordTool(registry: SurfaceRegistry, collaboration?: BrowserCollaborationService): ToolDefinition<{ action: string; format?: BrowserRecordingFormat }> {
  let recordings = browserRecordings.get(registry);
  if (!recordings) { recordings = new Map(); browserRecordings.set(registry, recordings); }
  const active = recordings;
  let starts = browserRecordingStarts.get(registry);
  if (!starts) { starts = new Set(); browserRecordingStarts.set(registry, starts); }
  const starting = starts;
  return {
    name: "browser.record",
    description: "Capture a short animated GIF of motion in this chat's shared browser. Use capture for three seconds of motion already visible, or start with format gif before an interaction and stop afterward. GIFs play in the chat tool card. Use browser.screenshot when a still frame is enough. Start defaults to MP4 for longer recordings. Requires ffmpeg and discards capture if browser control is lost.",
    tier: "standard", category: "browser", source: "builtin",
    parameters: {
      type: "object",
      properties: {
        action: { type: "string", enum: ["capture", "start", "stop", "status"], description: "Capture a three-second GIF now, start before an interaction, stop and save, or check status." },
        format: { type: "string", enum: ["gif", "mp4"], description: "Output format for start. Defaults to mp4. Capture always produces a GIF." },
      },
      required: ["action"],
    },
    async execute(input, context) {
      if (!context.sessionId || !context.projectRoot) return { ok: false, message: "A chat session and project are required." };
      if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
      if (context.executionNodeId) return { ok: false, message: "Browser recording currently requires a project on the gateway machine." };
      const key = context.sessionId;
      const existing = active.get(key);
      if (existing && (existing.userId !== context.userId || existing.projectRoot !== resolve(context.projectRoot))) return { ok: false, message: "Recording belongs to another user or project." };
      const finish = async (recording: BrowserRecording): Promise<ToolResult> => {
        await recording.done;
        if (active.get(key) === recording) active.delete(key);
        if (recording.error) return { ok: false, message: recording.error };
        const gif = recording.format === "gif";
        return {
          ok: true,
          message: gif ? "Browser GIF ready to play in chat." : `Recording saved to ${recording.output}`,
          data: { path: recording.output, frames: recording.frames, ...(gif ? { format: "gif" } : {}) },
        };
      };
      if (input.action === "status") return { ok: true, message: existing ? (existing.stopped ? "Recording is finishing or ready." : "Recording is active.") : "No recording for this chat." };
      if (input.action === "stop") {
        if (!existing) return { ok: false, message: "No recording for this chat." };
        existing.stopped = true;
        return finish(existing);
      }
      const capture = input.action === "capture";
      if (!capture && input.action !== "start") return { ok: false, message: "Action must be capture, start, stop, or status." };
      if (input.format !== undefined && input.format !== "gif" && input.format !== "mp4") return { ok: false, message: "Format must be gif or mp4." };
      if (capture && input.format === "mp4") return { ok: false, message: "Capture produces a GIF. Use start for MP4." };
      if (existing || starting.has(key)) return { ok: false, message: "Stop the existing recording first." };
      if (!collaboration?.onBrowserControlLost) return { ok: false, message: "Browser recording requires control-change monitoring." };
      const format = capture ? "gif" : input.format ?? "mp4";
      const durationMs = capture ? 3_000 : format === "gif" ? 20_000 : 60_000;
      const frameRate = format === "gif" ? 15 : 5;
      const frameInterval = 1_000 / frameRate;
      const signal = capture ? context.signal : undefined;
      starting.add(key);
      try {
        const surface = await ensureBrowserSurface(registry, context, undefined, collaboration);
        const check = () => {
          signal?.throwIfAborted();
          collaboration.assertAgentControl(surface.id);
          const session = collaboration.getSessionByBrowserId(surface.id);
          if (!session || session.sessionId !== context.sessionId || session.secretSafe || (session.status && session.status !== "ready") || surface.state !== "running") throw new Error("Browser capture permission was lost.");
        };
        check();
        const root = await realpath(context.projectRoot);
        const jaitDir = resolve(root, ".jait");
        await mkdir(jaitDir, { mode: 0o700 }).catch(error => { if (error.code !== "EEXIST") throw error; });
        const realJait = await realpath(jaitDir);
        const jaitRel = relative(root, realJait);
        if (jaitRel === ".." || jaitRel.startsWith(`..${sep}`) || jaitRel.startsWith(sep)) throw new Error("Artifact directory escapes the project.");
        const artifactDir = resolve(realJait, "artifacts");
        await mkdir(artifactDir, { mode: 0o700 }).catch(error => { if (error.code !== "EEXIST") throw error; });
        const actualDir = await realpath(artifactDir);
        const rel = relative(root, actualDir);
        if (rel === ".." || rel.startsWith(`..${sep}`) || rel.startsWith(sep)) throw new Error("Artifact directory escapes the project.");
        check();
        const directory = await mkdtemp(resolve(actualDir, "browser-recording-"));
        const output = resolve(actualDir, `browser-${randomUUID()}.${format}`);
        const projectRoot = resolve(context.projectRoot);
        const recording: BrowserRecording = {
          userId: context.userId,
          projectRoot,
          output: format === "gif" ? resolve(projectRoot, relative(root, output)) : output,
          format,
          stopped: false,
          revoked: false,
          frames: 0,
          unsubscribe: () => {},
          done: Promise.resolve(),
        };
        recording.unsubscribe = collaboration.onBrowserControlLost((id) => { if (id === surface.id) { recording.revoked = true; recording.stopped = true; } });
        try { check(); } catch (error) { recording.unsubscribe(); await rm(directory, { recursive: true, force: true }); throw error; }
        active.set(key, recording);
        recording.done = (async () => {
          let outputCreated = false;
          try {
            const deadline = Date.now() + durationMs;
            let totalBytes = 0;
            while (!recording.stopped && Date.now() < deadline) {
              const started = Date.now();
              check();
              const frame = resolve(directory, `frame-${String(recording.frames).padStart(5, "0")}.png`);
              await surface.screenshot(frame, signal, true);
              check();
              if (recording.revoked) throw new Error("Browser control changed; recording discarded.");
              const size = (await stat(frame)).size;
              totalBytes += size;
              if (size > 8 * 1024 * 1024 || totalBytes > 100 * 1024 * 1024) throw new Error("Recording exceeded its frame storage limit.");
              recording.frames++;
              await new Promise<void>(r => setTimeout(r, Math.max(0, frameInterval - (Date.now() - started))));
            }
            recording.stopped = true;
            if (recording.revoked) throw new Error("Browser control changed; recording discarded.");
            check();
            if (!recording.frames) throw new Error("No frames were captured.");
            const outputFile = await openFile(output, "wx", 0o600);
            outputCreated = true;
            await outputFile.close();
            const encodingArgs = format === "gif"
              ? ["-vf", "scale=800:600:force_original_aspect_ratio=decrease,split[frames][colors];[colors]palettegen=stats_mode=diff[palette];[frames][palette]paletteuse=diff_mode=rectangle", "-loop", "0"]
              : ["-vf", "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2", "-c:v", "libx264", "-pix_fmt", "yuv420p"];
            await runEncoder("ffmpeg", [
              "-hide_banner", "-loglevel", "error", "-y", "-filter_threads", "1", "-framerate", String(frameRate),
              "-i", resolve(directory, "frame-%05d.png"), ...encodingArgs, output,
            ], { timeout: 120_000, maxBuffer: 64 * 1024, signal });
            if (format === "gif" && (await stat(output)).size > 10 * 1024 * 1024) {
              throw new Error("GIF exceeded 10 MiB. Capture a shorter clip.");
            }
            check();
            if (recording.revoked) throw new Error("Browser control changed; recording discarded.");
            await chmod(output, 0o600);
            check();
            if (recording.revoked) throw new Error("Browser control changed; recording discarded.");
          } catch (error) {
            recording.error = recording.revoked ? "Browser control changed; recording discarded." : `Recording failed: ${error instanceof Error ? error.message : "unknown error"}`;
            if (outputCreated) await rm(output, { force: true }).catch(() => {});
          } finally {
            recording.stopped = true;
            recording.unsubscribe();
            await rm(directory, { recursive: true, force: true }).catch(() => {});
          }
        })();
        if (capture) return finish(recording);
        return {
          ok: true,
          message: `Browser ${format === "gif" ? "GIF" : "recording"} started. Use browser.record stop to save it. Capture ends after ${durationMs / 1_000} seconds.`,
        };
      } finally { starting.delete(key); }
    },
  };
}

async function clickWithActionReview(
  surface: BrowserSurface,
  selector: string,
  signal: AbortSignal | undefined,
  guard: BrowserClickGuard | undefined,
  context: ToolContext,
  consentManager: Pick<ConsentManager, "requestConsent"> | undefined,
): Promise<void> {
  if (!consentManager) return surface.click(selector, signal, guard);
  const review = await surface.reviewClick(selector, signal);
  signal?.throwIfAborted();
  const destination = new URL(review.destination);
  const source = new URL(review.documentUrl);
  const sameOriginLink = review.kind === "link" && ["https:", "http:"].includes(destination.protocol) &&
    destination.origin === source.origin && destination.search === "" && !destination.hash;
  if (!sameOriginLink) {
    if (!context.userId || context.requestedBy === "scheduler") throw new Error("This browser action needs interactive approval");
    destination.username = "";
    destination.password = "";
    const decision = await consentManager.requestConsent({
      actionId: context.actionId,
      toolName: "browser.click",
      individualApproval: true,
      summary: review.kind === "submit" ? `Submit form to ${destination.host || destination.protocol}` : `Click ${review.label || "browser control"}`,
      preview: { action: review.label, destination: destination.href, method: review.method, fields: review.fields },
      risk: "high",
      policy: { consentLevel: "dangerous", description: "Approve this exact browser action.", knownTool: true, source: "profile" },
      sessionId: context.consentSessionId ?? context.sessionId,
      signal,
    });
    if (!decision.approved || decision.decidedVia === "auto") throw new Error("Browser action was not approved");
  }
  signal?.throwIfAborted();
  await surface.click(selector, signal, guard ? { ...guard, review } : {
    reviewOnly: true, review, documentUrl: review.documentUrl, documentTimeOrigin: review.documentTimeOrigin,
    tagName: "", name: "", text: "",
  });
}

export function createBrowserInteractionTools(
  registry: SurfaceRegistry,
  collaboration?: BrowserCollaborationService,
  ws?: Pick<WsControlPlane, "proxyFsOp">,
  consentManager?: Pick<ConsentManager, "requestConsent">,
): ToolDefinition[] {
  const parseGuard = (expected: string) => z.object({ documentUrl: z.string().min(1).max(4096), documentTimeOrigin: z.number().finite(), tagName: z.string().min(1).max(100), name: z.string().max(200), text: z.string().max(200), inputType: z.string().max(50).optional(), option: z.object({ value: z.string().max(200), label: z.string().max(200) }).strict().optional() }).strict().parse(JSON.parse(expected));
  return [
    createBrowserRecordTool(registry, collaboration),
    makeActionTool<BrowserClickInput>(
      registry,
      collaboration,
      "browser.click",
      "Click one browser control and return the updated page snapshot. Give a CSS/Playwright selector, or use target with the control's full visible label to let configured System One confirm a unique matching control in one call. Target mode sends control labels and the target description to System One, is disabled in secret-safe sessions, and stops on ambiguity or page changes. Do not include credentials in target.",
      {
        selector: { type: "string", description: "CSS or Playwright selector. Supply either selector or target." },
        target: { type: "string", description: "One requested control, including its complete visible label, e.g. 'Open Settings'. Requires configured System One; do not include credentials." },
        expected: { type: "string", description: "Optional JSON identity from a fresh browser snapshot; reject changed or ambiguous targets." },
        browserId: { type: "string", description: "Browser surface ID. Auto-resolves to the preview browser when omitted." },
      },
      [],
      async (surface, input, signal, context) => {
        const selector = typeof input.selector === "string" ? input.selector.trim() : "";
        const target = typeof input.target === "string" ? input.target.trim() : "";
        if (Boolean(selector) === Boolean(target) || target.length > 500) throw new Error("Provide exactly one selector or target (at most 500 characters).");
        if (input.expected && !selector) throw new Error("Expected identity requires a selector.");
        if (selector) {
          const guard = input.expected ? parseGuard(input.expected) : undefined;
          if (guard || consentManager) {
            const controlLost = new AbortController();
            const unsubscribe = collaboration?.onBrowserControlLost?.(browserId => {
              if (browserId === surface.id) controlLost.abort();
            });
            const actionSignal = signal ? AbortSignal.any([signal, controlLost.signal]) : controlLost.signal;
            try {
              collaboration?.assertAgentControl(surface.id);
              if (isSecretSafeSession(resolveBrowserSessionMetadata(collaboration, surface.id))) throw new Error("Browser inference is suppressed in a secret-safe session.");
              await clickWithActionReview(surface, selector, actionSignal, guard, context, consentManager);
            } finally { unsubscribe?.(); }
          } else await surface.click(selector, signal);
          return { selector };
        }
        const controlLost = new AbortController();
        const unsubscribe = collaboration?.onBrowserControlLost?.(browserId => {
          if (browserId === surface.id) controlLost.abort();
        });
        const actionSignal = signal ? AbortSignal.any([signal, controlLost.signal]) : controlLost.signal;
        const assertCapture = () => {
          actionSignal.throwIfAborted();
          collaboration?.assertAgentControl(surface.id);
          if (isSecretSafeSession(resolveBrowserSessionMetadata(collaboration, surface.id))) {
            throw new Error("Browser inference is suppressed while this session is secret-safe. Return control after login first.");
          }
        };
        try {
          assertCapture();
          const snapshot = await surface.fastClickSnapshot(target, actionSignal);
          assertCapture();
          const selected = await chooseFastClickTarget(snapshot, target, context.apiKeys, actionSignal);
          assertCapture();
          await clickWithActionReview(surface, selected.selector, actionSignal, selected.guard, context, consentManager);
          // Once the click completed, report it even if the user takes control.
          return { selector: selected.selector, resolvedBy: "system-one" };
        } finally {
          unsubscribe?.();
        }
      },
    ),
    makeActionTool<BrowserTypeInput>(
      registry,
      collaboration,
      "browser.type",
      "Type text into an element and return the updated page snapshot. When a preview is active, automatically targets the preview browser.",
      {
        selector: { type: "string", description: "CSS or Playwright selector for the target input" },
        text: { type: "string", description: "Text to type" },
        expected: { type: "string", description: "Optional observed target identity; reject changed or ambiguous targets." },
        browserId: { type: "string", description: "Browser surface ID. Auto-resolves to the preview browser when omitted." },
      },
      ["selector", "text"],
      async (surface, input, signal) => {
        if (input.expected) {
          const guard = parseGuard(input.expected);
          const controlLost = new AbortController();
          const unsubscribe = collaboration?.onBrowserControlLost?.(id => { if (id === surface.id) controlLost.abort(); });
          const actionSignal = signal ? AbortSignal.any([signal, controlLost.signal]) : controlLost.signal;
          try {
            collaboration?.assertAgentControl(surface.id);
            if (isSecretSafeSession(resolveBrowserSessionMetadata(collaboration, surface.id))) throw new Error("Browser inference is suppressed in a secret-safe session.");
            await surface.typeText(input.selector, input.text, actionSignal, guard);
          } finally { unsubscribe?.(); }
        } else await surface.typeText(input.selector, input.text, signal);
        return { selector: input.selector };
      },
    ),
    makeActionTool<BrowserScrollInput>(
      registry,
      collaboration,
      "browser.scroll",
      "Scroll the browser viewport and return the updated page snapshot. When a preview is active, automatically targets the preview browser.",
      {
        x: { type: "number", description: "Horizontal scroll position" },
        y: { type: "number", description: "Vertical scroll position" },
        browserId: { type: "string", description: "Browser surface ID. Auto-resolves to the preview browser when omitted." },
      },
      ["x", "y"],
      async (surface, input, signal) => {
        await surface.scroll(input.x, input.y, signal);
        return { x: input.x, y: input.y };
      },
    ),
    makeActionTool<BrowserSelectInput>(
      registry,
      collaboration,
      "browser.select",
      "Select a value from a select element and return the updated page snapshot. When a preview is active, automatically targets the preview browser.",
      {
        selector: { type: "string", description: "CSS or Playwright selector for the select element" },
        value: { type: "string", description: "Option value to choose" },
        expected: { type: "string", description: "Optional observed target identity; reject changed or ambiguous targets." },
        browserId: { type: "string", description: "Browser surface ID. Auto-resolves to the preview browser when omitted." },
      },
      ["selector", "value"],
      async (surface, input, signal) => {
        if (input.expected) {
          const guard = parseGuard(input.expected);
          const controlLost = new AbortController();
          const unsubscribe = collaboration?.onBrowserControlLost?.(id => { if (id === surface.id) controlLost.abort(); });
          const actionSignal = signal ? AbortSignal.any([signal, controlLost.signal]) : controlLost.signal;
          try {
            collaboration?.assertAgentControl(surface.id);
            if (isSecretSafeSession(resolveBrowserSessionMetadata(collaboration, surface.id))) throw new Error("Browser inference is suppressed in a secret-safe session.");
            await surface.select(input.selector, input.value, actionSignal, guard);
          } finally { unsubscribe?.(); }
        } else await surface.select(input.selector, input.value, signal);
        return { selector: input.selector, value: input.value };
      },
    ),
    makeActionTool<BrowserWaitInput>(
      registry,
      collaboration,
      "browser.wait",
      "Wait for an element to appear and return the page snapshot once found. When a preview is active, automatically targets the preview browser.",
      {
        selector: { type: "string", description: "CSS or Playwright selector to wait for" },
        durationMs: { type: "number", description: "Bounded delay in milliseconds, 1–5000, instead of a selector" },
        timeoutMs: { type: "number", description: "Timeout in milliseconds (default 10000)" },
        browserId: { type: "string", description: "Browser surface ID. Auto-resolves to the preview browser when omitted." },
      },
      [],
      async (surface, input, signal) => {
        if (input.durationMs !== undefined) {
          const duration = z.number().int().min(1).max(5000).parse(input.durationMs);
          if (input.selector) throw new Error("Choose a selector or a duration.");
          const { setTimeout: delay } = await import("node:timers/promises");
          await delay(duration, undefined, { signal });
          return { durationMs: duration };
        }
        if (!input.selector) throw new Error("A selector or duration is required.");
        await surface.waitFor(input.selector, input.timeoutMs ?? 10000, signal);
        return { selector: input.selector, timeoutMs: input.timeoutMs ?? 10000 };
      },
    ),
    {
      name: "browser.eval",
      description: "Evaluate a JavaScript expression in the current page and return its value. Full DevTools-level access: reads globals, localStorage/sessionStorage, fetch() results, DOM state. Runs with userGesture and awaitPromise, so async expressions are awaited.",
      tier: "standard",
      category: "browser",
      source: "builtin",
      parameters: {
        type: "object",
        properties: {
          expression: { type: "string", description: "JavaScript expression or IIFE body to evaluate in the page" },
          timeoutMs: { type: "number", description: "Evaluation timeout in milliseconds (default 30000, max 300000)" },
          browserId: { type: "string", description: "Optional browser surface ID. Auto-resolves to the preview browser when omitted." },
        },
        required: ["expression"],
      },
      async execute(input: BrowserEvalInput, context: ToolContext): Promise<ToolResult> {
        if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
        const browserId = input.browserId?.trim() || undefined;
        const previewSession = resolveActivePreviewSession(collaboration, context);
        assertPreviewBrowserSelection(previewSession, browserId);
        collaboration?.assertAgentControl(previewSession?.browserId ?? browserId);
        const surface = await ensureBrowserSurface(registry, context, browserId, collaboration);
        const result = await surface.evaluate(input.expression, {
          timeoutMs: input.timeoutMs,
          signal: context.signal,
        });
        return {
          ok: result.ok,
          message: result.ok
            ? "browser.eval executed"
            : `browser.eval failed: ${result.error ?? "unknown error"}`,
          data: { browserId: surface.id, result },
        };
      },
    },
    {
      name: "browser.network",
      description: "Read the page's live network log captured over Chrome DevTools Protocol (Network domain): every request/response with method, URL, status, headers, request POST payload and response body. Filter by URL/method/status, page through with sinceSeq, clear when done. Full DevTools access, including OAuth token requests.",
      tier: "standard",
      category: "browser",
      source: "builtin",
      parameters: {
        type: "object",
        properties: {
          limit: { type: "number", description: "Max entries to return (default 50, max 1000)" },
          bodyLimit: { type: "number", description: "Max characters per captured body (default 20000, max 200000)" },
          sinceSeq: { type: "number", description: "Only return entries with seq greater than this value" },
          urlIncludes: { type: "string", description: "Case-insensitive substring filter on the request URL" },
          urlRegex: { type: "string", description: "Regular expression filter on the request URL" },
          method: { type: "string", description: "HTTP method filter, e.g. POST" },
          statusAtLeast: { type: "number", description: "Only entries with status >= this value" },
          includeHeaders: { type: "boolean", description: "Include request/response headers (default false)" },
          includeBodies: { type: "boolean", description: "Include request/response bodies (default true)" },
          clear: { type: "boolean", description: "Clear the captured buffer before returning" },
          browserId: { type: "string", description: "Optional browser surface ID. Auto-resolves to the preview browser when omitted." },
        },
      },
      async execute(input: BrowserNetworkInput, context: ToolContext): Promise<ToolResult> {
        if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
        const browserId = input.browserId?.trim() || undefined;
        const previewSession = resolveActivePreviewSession(collaboration, context);
        assertPreviewBrowserSelection(previewSession, browserId);
        collaboration?.assertAgentControl(previewSession?.browserId ?? browserId);
        const surface = await ensureBrowserSurface(registry, context, browserId, collaboration);
        const query: BrowserNetworkQuery = {
          limit: input.limit,
          bodyLimit: input.bodyLimit,
          sinceSeq: input.sinceSeq,
          urlIncludes: input.urlIncludes,
          urlRegex: input.urlRegex,
          method: input.method,
          statusAtLeast: input.statusAtLeast,
          includeHeaders: input.includeHeaders,
          includeBodies: input.includeBodies,
          clear: input.clear,
        };
        const log = await surface.networkLog(query, context.signal);
        return {
          ok: true,
          message: `${log.entries.length} network request(s) captured (nextSeq=${log.nextSeq})`,
          data: { browserId: surface.id, ...log },
        };
      },
    },
    {
      name: "browser.screenshot",
      description: "Capture one still frame of the browser and display it inline in chat. Use browser.record for a short GIF when the user needs to see motion or timing. Do not call image.view afterward or display the same image again.",
      tier: "standard",
      category: "browser",
      source: "builtin",
      parameters: {
        type: "object",
        properties: {
          path: { type: "string", description: "Optional output file path relative to the active project. Default: .jait/shots/browser-<id>.png" },
          browserId: { type: "string", description: "Optional browser surface ID" },
        },
      },
      async execute(input: BrowserScreenshotInput, context: ToolContext): Promise<ToolResult> {
        if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
        const browserId = input.browserId?.trim() || undefined;
        const previewSession = resolveActivePreviewSession(collaboration, context);
        assertPreviewBrowserSelection(previewSession, browserId);
        collaboration?.assertAgentControl(previewSession?.browserId ?? browserId);
        const surface = await ensureBrowserSurface(registry, context, browserId, collaboration);
        const session = resolveBrowserSessionMetadata(collaboration, surface.id);
        if (isSecretSafeSession(session)) {
          return {
            ok: false,
            message: "Browser screenshot suppressed because the session is marked secret-safe",
            data: {
              browserId: surface.id,
              captureSuppressed: true,
              suppressionReason: "Browser capture is suppressed while the session is marked secret-safe.",
            },
          };
        }
        // The capture belongs to the active project; the gateway copy below
        // remains a display cache for the boundary-protected image route.
        const projectPath = /^[A-Za-z]:[\\\\/]/.test(context.projectRoot) ? win32 : { resolve };
        const outputPath = projectPath.resolve(context.projectRoot,
          input.path?.trim() || `.jait/shots/browser-${randomUUID()}.png`);
        const screenshotPath = await surface.screenshot(outputPath, context.signal);
        const extension = /\.(png|jpe?g|webp|gif)$/i.exec(screenshotPath)?.[0].toLowerCase() ?? ".png";
        // The image route only serves paths inside the chat's project root, so
        // the display cache must be project-scoped rather than cwd-scoped.
        const displayDir = projectPath.resolve(context.projectRoot, ".jait", "shots");
        const displayPath = projectPath.resolve(displayDir, `browser-${randomUUID()}${extension}`);
        let bytes: Buffer;
        try {
          bytes = await readFile(screenshotPath);
        } catch (error) {
          if (!context.executionNodeId || !ws) throw error;
          const remote = await ws.proxyFsOp<{ content: string }>(
            context.executionNodeId, "readBinary", { path: screenshotPath },
          );
          bytes = Buffer.from(remote.content, "base64");
        }
        await mkdir(displayDir, { recursive: true });
        await writeFile(displayPath, bytes);
        return {
          ok: true,
          message: `Screenshot saved to ${screenshotPath} and displayed in chat. Do not call image.view or display this screenshot again.`,
          data: { browserId: surface.id, result: { path: displayPath, capturePath: screenshotPath } },
        };
      },
    },
  ];
}

export function createWebFetchTool(guard = new SSRFGuard()): ToolDefinition<WebFetchInput> {
  return {
    name: "web.fetch",
    description: "Fetch URL content with SSRF protections for public web access",
    tier: "standard",
    category: "web",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        url: { type: "string", description: "Public URL to fetch" },
        method: { type: "string", description: "HTTP method" },
        body: { type: "string", description: "Request body" },
        timeoutMs: { type: "number", description: "Request timeout in ms" },
        ignoreTlsErrors: { type: "boolean", description: "Allow retry with TLS verification disabled" },
      },
      required: ["url"],
    },
    async execute(input, context): Promise<ToolResult> {
      if (context?.signal?.aborted) return { ok: false, message: "Cancelled" };
      const url = guard.validate(input.url).toString();
      const timeoutMs = input.timeoutMs ?? 15000;
      const maxBytes = input.maxBytes ?? 50_000;
      const controller = new AbortController();
      // Link external abort signal to our controller so cancellation propagates
      if (context?.signal) {
        if (context.signal.aborted) { controller.abort(); }
        else { context.signal.addEventListener("abort", () => controller.abort(), { once: true }); }
      }
      const timeout = setTimeout(() => controller.abort(), timeoutMs);
      const ignoreTlsErrors =
        input.ignoreTlsErrors === true || process.env["WEB_FETCH_IGNORE_TLS_ERRORS"] === "true";
      try {
        const { response, insecureTlsUsed } = await fetchWithTlsFallback(
          url,
          {
            method: input.method ?? "GET",
            body: input.body,
            headers: input.headers,
            signal: controller.signal,
          },
          ignoreTlsErrors,
        );
        const text = await response.text();
        return {
          ok: response.ok,
          message: response.ok
            ? insecureTlsUsed
              ? `Fetched ${url} (TLS verification disabled)`
              : `Fetched ${url}`
            : `Request failed with ${response.status}`,
          data: {
            url,
            status: response.status,
            contentType: response.headers.get("content-type"),
            body: text.slice(0, maxBytes),
            insecureTlsUsed,
          },
        };
      } catch (err) {
        const message = extractErrorMessage(err);
        return {
          ok: false,
          message: `Fetch failed: ${message}`,
          data: { url, error: message },
        };
      } finally {
        clearTimeout(timeout);
      }
    },
  };
}

export function createWebSearchTool(guard = new SSRFGuard()): ToolDefinition<WebSearchInput> {
  return {
    name: "web.search",
    description: "Search the public web (auto, openai, brave, perplexity, grok, gemini, kimi)",
    tier: "standard",
    category: "web",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        query: { type: "string", description: "Search query" },
        provider: { type: "string", description: "Provider: auto|openai|brave|perplexity|grok|gemini|kimi" },
        limit: { type: "number", description: "Maximum results to return" },
      },
      required: ["query"],
    },
    async execute(input, context): Promise<ToolResult> {
      if (context?.signal?.aborted) return { ok: false, message: "Cancelled" };
      const requestedProvider = input.provider ?? "auto";
      const getApiKey = (name: string) =>
        normalizeApiKey(context.apiKeys?.[name])
        ?? normalizeApiKey(process.env[name])
        // Fall back to API keys configured on Jait backend instances, so the
        // backend settings section fully replaces the per-provider key fields.
        ?? backendInstanceApiKey(context.apiKeys, name);
      const provider = resolveWebSearchProvider(requestedProvider, getApiKey);
      const limit = Math.max(1, Math.min(input.limit ?? 5, 10));
      const openaiOptions = {
        apiKey: getApiKey("OPENAI_API_KEY"),
        baseUrl: normalizeApiKey(context.apiKeys?.["OPENAI_BASE_URL"]) ?? process.env["OPENAI_BASE_URL"],
        model:
          normalizeApiKey(context.apiKeys?.["OPENAI_WEB_SEARCH_MODEL"])
          ?? normalizeApiKey(context.apiKeys?.["OPENAI_MODEL"])
          ?? process.env["OPENAI_WEB_SEARCH_MODEL"]
          ?? process.env["OPENAI_MODEL"]
          ?? DEFAULT_OPENAI_WEB_SEARCH_MODEL,
      };

      // In auto mode a resolved provider that fails upstream (e.g. Perplexity
      // via OpenRouter returning HTTP 402) should degrade to OpenAI web_search
      // instead of failing every agent search. Explicit providers are honoured.
      const withAutoFallback = async (pending: Promise<ToolResult>, providerName: string): Promise<ToolResult> => {
        const resolved = await pending;
        if (requestedProvider !== "auto" || resolved.ok || context?.signal?.aborted) return resolved;
        if (!openaiOptions.apiKey) return resolved;
        const status = (resolved.data as { status?: unknown } | undefined)?.status;
        return searchOpenAI(
          guard,
          input.query,
          limit,
          openaiOptions,
          `${providerName} web search failed${typeof status === "number" ? ` (HTTP ${status})` : ""}, falling back to openai web_search`,
          providerName,
          "upstream_http",
        );
      };

      if (provider === "brave") {
        const apiKey = getApiKey("BRAVE_API_KEY");
        if (!apiKey) {
          return searchOpenAI(
            guard,
            input.query,
            limit,
            openaiOptions,
            "Missing BRAVE_API_KEY, falling back to openai web_search",
            "brave",
          );
        }
        return withAutoFallback(searchBrave(guard, input.query, limit, apiKey), "brave");
      }

      if (provider === "perplexity") {
        const perplexityKey = getApiKey("PERPLEXITY_API_KEY");
        const openRouterKey = getApiKey("OPENROUTER_API_KEY");
        if (!perplexityKey && !openRouterKey) {
          return searchOpenAI(
            guard,
            input.query,
            limit,
            openaiOptions,
            "Missing PERPLEXITY_API_KEY/OPENROUTER_API_KEY, falling back to openai web_search",
            "perplexity",
          );
        }
        return withAutoFallback(searchPerplexity(guard, input.query, limit, { perplexityKey, openRouterKey }), "perplexity");
      }

      if (provider === "grok") {
        const apiKey = getApiKey("XAI_API_KEY");
        if (!apiKey) {
          return searchOpenAI(
            guard,
            input.query,
            limit,
            openaiOptions,
            "Missing XAI_API_KEY, falling back to openai web_search",
            "grok",
          );
        }
        return withAutoFallback(searchGrok(guard, input.query, limit, apiKey), "grok");
      }

      if (provider === "gemini") {
        const apiKey = getApiKey("GEMINI_API_KEY");
        if (!apiKey) {
          return searchOpenAI(
            guard,
            input.query,
            limit,
            openaiOptions,
            "Missing GEMINI_API_KEY, falling back to openai web_search",
            "gemini",
          );
        }
        return withAutoFallback(searchGemini(guard, input.query, limit, apiKey), "gemini");
      }

      if (provider === "kimi") {
        const apiKey = getApiKey("MOONSHOT_API_KEY");
        if (!apiKey) {
          return searchOpenAI(
            guard,
            input.query,
            limit,
            openaiOptions,
            "Missing MOONSHOT_API_KEY, falling back to openai web_search",
            "kimi",
          );
        }
        return withAutoFallback(searchKimi(guard, input.query, limit, apiKey), "kimi");
      }

      if (provider === "openai") {
        return searchOpenAI(guard, input.query, limit, openaiOptions);
      }
      return searchOpenAI(
        guard,
        input.query,
        limit,
        openaiOptions,
        `Provider '${provider}' not available, using openai web_search`,
      );
    },
  };
}

function normalizeApiKey(value: string | undefined): string | undefined {
  const trimmed = value?.trim();
  return trimmed ? trimmed : undefined;
}

/**
 * Settings keys that also exist as per-instance API keys on Jait backend
 * instances (Settings → Jait backends). Web search reads these keys; when the
 * standalone setting is absent, fall back to the matching backend instance's
 * key so configuring e.g. a Moonshot backend is enough for Kimi web search.
 */
const WEB_SEARCH_INSTANCE_KEY_FALLBACKS: Record<string, readonly JaitBackend[]> = {
  PERPLEXITY_API_KEY: ["perplexity"],
  OPENROUTER_API_KEY: ["openrouter"],
  XAI_API_KEY: ["grok"],
  GEMINI_API_KEY: ["gemini"],
  MOONSHOT_API_KEY: ["moonshot", "kimi"],
};

function backendInstanceApiKey(
  apiKeys: Record<string, string> | undefined,
  name: string,
): string | undefined {
  const types = WEB_SEARCH_INSTANCE_KEY_FALLBACKS[name];
  if (!types || !apiKeys) return undefined;
  const instances = parseJaitBackendInstances(apiKeys["JAIT_BACKEND_INSTANCES"]);
  for (const type of types) {
    const match = instances.find((instance) => instance.type === type && instance.apiKey);
    if (match?.apiKey) return match.apiKey;
  }
  return undefined;
}

function resolveWebSearchProvider(
  provider: WebSearchProvider,
  getApiKey: (name: string) => string | undefined,
): ResolvedWebSearchProvider {
  if (provider !== "auto") {
    return provider;
  }
  // Dedicated search credentials first. An OpenRouter key is a generic chat
  // credential: on its own it must not hijack auto search to Perplexity via
  // OpenRouter (paid sonar-pro, often HTTP 402) when OpenAI web_search is
  // available, so it is only used for Perplexity after OpenAI.
  if (getApiKey("BRAVE_API_KEY")) return "brave";
  if (getApiKey("PERPLEXITY_API_KEY")) return "perplexity";
  if (getApiKey("OPENAI_API_KEY")) return "openai";
  if (getApiKey("OPENROUTER_API_KEY")) return "perplexity";
  if (getApiKey("XAI_API_KEY")) return "grok";
  if (getApiKey("GEMINI_API_KEY")) return "gemini";
  if (getApiKey("MOONSHOT_API_KEY")) return "kimi";
  return "openai";
}

async function searchOpenAI(
  guard: SSRFGuard,
  query: string,
  limit: number,
  options: {
    apiKey?: string;
    baseUrl?: string;
    model?: string;
  },
  prefixMessage?: string,
  requestedProvider?: string,
  fallbackReason = "missing_provider_key",
): Promise<ToolResult> {
  const fallback = requestedProvider ? { requestedProvider, fallbackReason } : {};
  const apiKey = normalizeApiKey(options.apiKey);
  if (!apiKey) {
    return {
      ok: false,
      message: `${prefixMessage ? `${prefixMessage}. ` : ""}Missing OPENAI_API_KEY`,
      data: { provider: "openai", ...fallback, code: "missing_api_key", query, results: [] },
    };
  }
  const baseUrl = options.baseUrl?.trim() || DEFAULT_OPENAI_BASE_URL;
  const endpoint = `${baseUrl.replace(/\/+$/, "")}/responses`;
  const model = options.model?.trim() || DEFAULT_OPENAI_WEB_SEARCH_MODEL;

  try {
    const url = guard.validate(endpoint);
    const response = await fetch(url, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${apiKey}`,
      },
      body: JSON.stringify({
        model,
        tools: [{ type: "web_search" }],
        input: `Provide up to ${limit} web search results for: ${query}`,
      }),
    });
    if (!response.ok) {
      return {
        ok: false,
        message: `${prefixMessage ? `${prefixMessage}. ` : ""}OpenAI web_search failed (HTTP ${response.status}). Check provider credentials, model and endpoint settings.`,
        data: { provider: "openai", ...fallback, code: "upstream_http", status: response.status, query, results: [] },
      };
    }

    const data = await response.json() as OpenAIWebSearchResponse;
    const { results, summary } = extractOpenAIWebSearchResults(data, query, limit);
    return {
      ok: true,
      message: prefixMessage
        ? `${prefixMessage}. Search results (openai)`
        : "Search results (openai)",
      data: {
        provider: "openai",
        ...fallback,
        model,
        query,
        results,
        summary,
      },
    };
  } catch {
    return {
      ok: false,
      message: `${prefixMessage ? `${prefixMessage}. ` : ""}OpenAI web_search failed. Check the endpoint, network connection and provider response.`,
      data: { provider: "openai", ...fallback, code: "unavailable", query, results: [] },
    };
  }
}

function webSearchHttpFailure(provider: string, query: string, response: Response): ToolResult {
  void response.body?.cancel().catch(() => undefined);
  return {
    ok: false,
    message: `Web search (${provider}) failed (HTTP ${response.status}).`,
    data: { provider, code: "upstream_http", status: response.status, query, results: [] },
  };
}

async function searchBrave(
  guard: SSRFGuard,
  query: string,
  limit: number,
  apiKey: string,
): Promise<ToolResult> {
  try {
    const url = guard.validate(
      `https://api.search.brave.com/res/v1/web/search?q=${encodeURIComponent(query)}&count=${limit}`,
    );
    const response = await fetch(url, {
      headers: {
        Accept: "application/json",
        "X-Subscription-Token": apiKey,
      },
    });
    if (!response.ok) return webSearchHttpFailure("brave", query, response);
    const data = await response.json() as {
      web?: { results?: Array<{ title?: string; url?: string; description?: string }> };
    };
    const results = (data.web?.results ?? [])
      .slice(0, limit)
      .map((entry) => ({
        title: entry.title ?? "",
        url: entry.url ?? "",
        snippet: entry.description ?? "",
      }))
      .filter((entry) => entry.title || entry.url || entry.snippet);
    return {
      ok: true,
      message: "Search results (brave)",
      data: { provider: "brave", query, results },
    };
  } catch (err) {
    return {
      ok: false,
      message: `Brave search failed: ${extractErrorMessage(err)}`,
      data: { provider: "brave", query, results: [] },
    };
  }
}

async function searchPerplexity(
  guard: SSRFGuard,
  query: string,
  limit: number,
  keys: { perplexityKey?: string; openRouterKey?: string },
): Promise<ToolResult> {
  const useOpenRouter = !keys.perplexityKey && Boolean(keys.openRouterKey);
  const apiKey = useOpenRouter ? keys.openRouterKey : keys.perplexityKey;
  if (!apiKey) {
    return {
      ok: false,
      message: "Perplexity search failed: missing API key",
      data: { provider: "perplexity", query, results: [] },
    };
  }
  const model = useOpenRouter
    ? (process.env["PERPLEXITY_OPENROUTER_MODEL"]?.trim() || DEFAULT_PERPLEXITY_OPENROUTER_MODEL)
    : (process.env["PERPLEXITY_MODEL"]?.trim() || DEFAULT_PERPLEXITY_MODEL);
  const endpoint = useOpenRouter
    ? "https://openrouter.ai/api/v1/chat/completions"
    : "https://api.perplexity.ai/chat/completions";

  try {
    const url = guard.validate(endpoint);
    const response = await fetch(url, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${apiKey}`,
      },
      body: JSON.stringify({
        model,
        messages: [{ role: "user", content: `Provide up to ${limit} web results for: ${query}` }],
      }),
    });
    if (!response.ok) return webSearchHttpFailure("perplexity", query, response);
    const data = await response.json() as {
      choices?: Array<{ message?: { content?: string } }>;
      citations?: string[];
    };
    const content = data.choices?.[0]?.message?.content ?? "";
    const citationResults = (data.citations ?? [])
      .slice(0, limit)
      .map((citationUrl) => ({
        title: safeHostname(citationUrl),
        url: citationUrl,
        snippet: content.slice(0, 500),
      }));
    const results = citationResults.length > 0
      ? citationResults
      : [{ title: query, url: "", snippet: content }];
    return {
      ok: true,
      message: "Search results (perplexity)",
      data: { provider: "perplexity", query, results },
    };
  } catch (err) {
    return {
      ok: false,
      message: `Perplexity search failed: ${extractErrorMessage(err)}`,
      data: { provider: "perplexity", query, results: [] },
    };
  }
}

async function searchGrok(
  guard: SSRFGuard,
  query: string,
  limit: number,
  apiKey: string,
): Promise<ToolResult> {
  const model = process.env["GROK_MODEL"]?.trim() || DEFAULT_GROK_MODEL;
  try {
    const url = guard.validate("https://api.x.ai/v1/responses");
    const response = await fetch(url, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${apiKey}`,
      },
      body: JSON.stringify({
        model,
        input: query,
        tools: [{ type: "web_search" }],
      }),
    });
    if (!response.ok) return webSearchHttpFailure("grok", query, response);
    const data = await response.json() as {
      output_text?: string;
      citations?: string[];
      output?: Array<{ content?: Array<{ type?: string; text?: string }> }>;
    };
    const contentFromOutput = (data.output ?? [])
      .flatMap((output) => output.content ?? [])
      .find((part) => part.type === "output_text" && typeof part.text === "string")?.text;
    const content = contentFromOutput ?? data.output_text ?? "";
    const citationResults = (data.citations ?? [])
      .slice(0, limit)
      .map((citationUrl) => ({
        title: safeHostname(citationUrl),
        url: citationUrl,
        snippet: content.slice(0, 500),
      }));
    const results = citationResults.length > 0
      ? citationResults
      : [{ title: query, url: "", snippet: content }];
    return {
      ok: true,
      message: "Search results (grok)",
      data: { provider: "grok", query, results },
    };
  } catch (err) {
    return {
      ok: false,
      message: `Grok search failed: ${extractErrorMessage(err)}`,
      data: { provider: "grok", query, results: [] },
    };
  }
}

async function searchGemini(
  guard: SSRFGuard,
  query: string,
  limit: number,
  apiKey: string,
): Promise<ToolResult> {
  const model = process.env["GEMINI_MODEL"]?.trim() || DEFAULT_GEMINI_MODEL;
  try {
    const endpoint = `https://generativelanguage.googleapis.com/v1beta/models/${encodeURIComponent(model)}:generateContent?key=${encodeURIComponent(apiKey)}`;
    const url = guard.validate(endpoint);
    const response = await fetch(url, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        contents: [{ parts: [{ text: query }] }],
        tools: [{ google_search: {} }],
      }),
    });
    if (!response.ok) return webSearchHttpFailure("gemini", query, response);
    const data = await response.json() as {
      candidates?: Array<{
        content?: { parts?: Array<{ text?: string }> };
        groundingMetadata?: {
          groundingChunks?: Array<{ web?: { uri?: string; title?: string } }>;
        };
      }>;
    };
    const candidate = data.candidates?.[0];
    const content = (candidate?.content?.parts ?? [])
      .map((part) => part.text ?? "")
      .join("\n")
      .trim();
    const grounded = (candidate?.groundingMetadata?.groundingChunks ?? [])
      .map((chunk) => chunk.web)
      .filter((web): web is { uri?: string; title?: string } => Boolean(web && web.uri))
      .slice(0, limit)
      .map((web) => ({
        title: web.title ?? safeHostname(web.uri ?? ""),
        url: web.uri ?? "",
        snippet: content.slice(0, 500),
      }));
    const results = grounded.length > 0
      ? grounded
      : [{ title: query, url: "", snippet: content }];
    return {
      ok: true,
      message: "Search results (gemini)",
      data: { provider: "gemini", query, results },
    };
  } catch (err) {
    return {
      ok: false,
      message: `Gemini search failed: ${extractErrorMessage(err)}`,
      data: { provider: "gemini", query, results: [] },
    };
  }
}

async function searchKimi(
  guard: SSRFGuard,
  query: string,
  limit: number,
  apiKey: string,
): Promise<ToolResult> {
  const baseUrl = process.env["KIMI_BASE_URL"]?.trim() || DEFAULT_KIMI_BASE_URL;
  const model = process.env["KIMI_MODEL"]?.trim() || DEFAULT_KIMI_MODEL;
  const endpoint = `${baseUrl.replace(/\/+$/, "")}/chat/completions`;
  try {
    const url = guard.validate(endpoint);
    const response = await fetch(url, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${apiKey}`,
      },
      body: JSON.stringify({
        model,
        messages: [{ role: "user", content: query }],
        tools: [{ type: "builtin_function", function: { name: "$web_search" } }],
        tool_choice: "auto",
      }),
    });
    if (!response.ok) return webSearchHttpFailure("kimi", query, response);
    const data = await response.json() as {
      search_results?: Array<{ title?: string; url?: string; content?: string }>;
      choices?: Array<{ message?: { content?: string } }>;
    };
    const results = (data.search_results ?? [])
      .slice(0, limit)
      .map((entry) => ({
        title: entry.title ?? safeHostname(entry.url ?? ""),
        url: entry.url ?? "",
        snippet: entry.content ?? "",
      }))
      .filter((entry) => entry.title || entry.url || entry.snippet);
    if (results.length === 0) {
      results.push({
        title: query,
        url: "",
        snippet: data.choices?.[0]?.message?.content ?? "",
      });
    }
    return {
      ok: true,
      message: "Search results (kimi)",
      data: { provider: "kimi", query, results },
    };
  } catch (err) {
    return {
      ok: false,
      message: `Kimi search failed: ${extractErrorMessage(err)}`,
      data: { provider: "kimi", query, results: [] },
    };
  }
}

function safeHostname(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return url || "source";
  }
}

type OpenAIWebSearchResponse = {
  error?: { message?: string };
  output_text?: string;
  output?: Array<{
    type?: string;
    action?: {
      sources?: Array<{ url?: string; title?: string }>;
    };
    content?: Array<{
      type?: string;
      text?: string;
      annotations?: Array<{
        type?: string;
        url?: string;
        title?: string;
      }>;
    }>;
  }>;
};

function extractOpenAIWebSearchResults(
  data: OpenAIWebSearchResponse,
  query: string,
  limit: number,
): { results: Array<{ title: string; url: string; snippet: string }>; summary: string } {
  const contentBlocks = (data.output ?? []).flatMap((entry) => entry.content ?? []);
  const summary = normalizeText(
    data.output_text
      || contentBlocks
        .filter((block) => block.type === "output_text" && typeof block.text === "string")
        .map((block) => block.text ?? "")
        .join("\n"),
  );

  const sourceMap = new Map<string, { title: string; url: string; snippet: string }>();
  const push = (source: { url?: string; title?: string }) => {
    const url = source.url?.trim() ?? "";
    if (!url || sourceMap.has(url)) return;
    sourceMap.set(url, {
      title: source.title?.trim() || safeHostname(url),
      url,
      snippet: summary.slice(0, 500),
    });
  };

  for (const entry of data.output ?? []) {
    for (const source of entry.action?.sources ?? []) push(source);
  }
  for (const block of contentBlocks) {
    for (const annotation of block.annotations ?? []) {
      if (annotation.type === "url_citation") {
        push(annotation);
      }
    }
  }

  const results = Array.from(sourceMap.values()).slice(0, limit);
  if (results.length === 0) {
    results.push({
      title: query,
      url: "",
      snippet: summary || "OpenAI web_search returned no citation URLs.",
    });
  }
  return { results, summary };
}

function normalizeText(value: string): string {
  return value.replace(/\s+/g, " ").trim();
}

function extractErrorMessage(err: unknown): string {
  if (err instanceof Error) return err.message;
  return String(err);
}

function isTlsFailure(err: unknown): boolean {
  const msg = extractErrorMessage(err).toLowerCase();
  return (
    msg.includes("certificate") ||
    msg.includes("self signed") ||
    msg.includes("unable to get local issuer certificate") ||
    msg.includes("tls")
  );
}

async function fetchWithTlsFallback(
  url: string,
  init: FetchWithTlsInit,
  allowInsecureTls: boolean,
): Promise<{ response: Response; insecureTlsUsed: boolean }> {
  try {
    const response = await fetch(url, init);
    return { response, insecureTlsUsed: false };
  } catch (err) {
    if (!allowInsecureTls || !isTlsFailure(err)) throw err;
    const retryInit: FetchWithTlsInit = {
      ...init,
      tls: { rejectUnauthorized: false },
    };
    const response = await fetch(url, retryInit);
    return { response, insecureTlsUsed: true };
  }
}


export function createBrowserSandboxStartTool(sandboxManager = new SandboxManager()): ToolDefinition<BrowserSandboxStartInput> {
  return {
    name: "browser.sandbox.start",
    description: "Start Chromium sandbox container with noVNC access",
    tier: "standard",
    category: "browser",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        novncPort: { type: "number", description: "Host noVNC port (default 6080)" },
        vncPort: { type: "number", description: "Host VNC port (default 5900)" },
        mountMode: { type: "string", description: "Project mount mode: none, read-only, read-write" },
      },
      required: [],
    },
    async execute(input, context): Promise<ToolResult> {
      const result = await sandboxManager.startBrowserSandbox({
        projectRoot: context.projectRoot,
        novncPort: input.novncPort,
        vncPort: input.vncPort,
        mountMode: input.mountMode ?? "read-only",
      });

      return {
        ok: true,
        message: "Sandbox browser started",
        data: result,
      };
    },
  };
}

/** Shares the same visible-session and human-control boundary as other browser tools. */
export function createBrowserIntelligenceTools(
  registry: SurfaceRegistry,
  collaboration?: BrowserCollaborationService,
  intelligence: BrowserIntelligence = new StagehandBrowserIntelligence(),
): ToolDefinition[] {
  const instruction = z.string().trim().min(1).max(4000);
  const observe = z.object({ instruction }).strict();
  const extract = z.object({ instruction, fields: z.unknown() }).strict()
    .transform(body => ({ ...body, fields: extractionFieldsSchema.parse(body.fields) }));
  const check = z.object({ selector: z.string().min(1).max(1000), text: z.string().max(4000).optional() }).strict();
  const fields = { type: "array", items: { type: "object", properties: {
    name: { type: "string" }, description: { type: "string" }, type: { type: "string", enum: ["string", "number", "boolean", "strings"] },
  }, required: ["name", "description", "type"] } };
  return ["observe", "extract", "check"].map((operation): ToolDefinition => ({
    name: `browser.${operation}`, tier: "standard", category: "browser", source: "builtin",
    description: operation === "observe"
      ? "Use Stagehand to discover controls in this chat's visible browser. Returns candidate workflow steps without executing them. Review then use normal browser tools; save successful steps with browser.workflow.save. Page content goes to the configured model; suppressed in secret-safe sessions. Requires a provider API key and Docker live browser."
      : operation === "extract"
        ? "Extract typed fields from the visible page using Stagehand. Return values are observations, not proof that a workflow completed. Page content goes to the configured model; suppressed in secret-safe sessions. Requires a provider API key and Docker live browser."
        : "Check that an element exists and optionally contains the expected text, without model inference. Fails the workflow when its expected result is absent.",
    parameters: operation === "check"
      ? { type: "object", properties: { selector: { type: "string" }, text: { type: "string" } }, required: ["selector"] }
      : { type: "object", properties: { instruction: { type: "string" }, ...(operation === "extract" ? { fields } : {}) }, required: operation === "extract" ? ["instruction", "fields"] : ["instruction"] },
    async execute(input, context) {
      const body = operation === "observe" ? observe.parse(input) : operation === "extract" ? extract.parse(input) : check.parse(input);
      if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
      const preview = resolveActivePreviewSession(collaboration, context);
      collaboration?.assertAgentControl(preview?.browserId);
      const surface = await ensureBrowserSurface(registry, context, undefined, collaboration);
      const assertCapture = () => {
        collaboration?.assertAgentControl(surface.id);
        if (isSecretSafeSession(resolveBrowserSessionMetadata(collaboration, surface.id))) {
          throw new Error("Browser inference and checks are suppressed while this session is secret-safe. Return control after login first.");
        }
      };
      assertCapture();
      let data: unknown;
      if (operation === "check") {
        const expected = check.parse(body);
        const inspection = await surface.inspect(expected.selector, context.signal);
        assertCapture();
        const target = inspection.target;
        const ok = Boolean(target?.found && (expected.text === undefined || (target.text ?? "").includes(expected.text)));
        return { ok, message: ok ? "Expected browser result verified" : "Expected browser result missing; workflow stopped", data: { matched: ok } };
      }
      try {
        data = operation === "observe"
          ? await intelligence.observe(surface, observe.parse(body).instruction, context)
          : await intelligence.extract(surface, extract.parse(body).instruction, extract.parse(body).fields, context);
      } catch (error) {
        // SDK errors may echo page content or credentials; retain only safe configuration guidance.
        const raw = error instanceof Error ? error.message : "";
        const message = /incorrect api key|invalid api key|authentication|unauthorized|\b401\b/i.test(raw)
          ? "Stagehand's model provider rejected the API key. Update that provider key in Settings before retrying."
          : /^(Stagehand needs |Stagehand requires |The visible browser tab changed)/.test(raw)
            ? raw : context.signal?.aborted ? "Cancelled" : "Stagehand could not read this page. Inspect the browser, configuration and extension compatibility before retrying.";
        return { ok: false, message };
      }
      assertCapture();
      return { ok: true, message: operation === "observe" ? "Discovered browser actions; review before executing" : "Structured browser extraction", data };
    },
  }));
}
