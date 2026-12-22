import { resolveChatNodeId } from "@jait/shared";
import type { AppConfig } from "../config.js";
import { uuidv7 } from "../db/uuidv7.js";
import type { CliProviderAdapter } from "../providers/contracts.js";
import type { ProviderRegistry } from "../providers/registry.js";
import { RemoteCliProvider } from "../providers/remote-cli-provider.js";
import type { WsControlPlane } from "../ws.js";
import type { ProjectService } from "./projects.js";
import { generateTitleViaApi, generateTitleViaTurn, normalizeGeneratedThreadTitle } from "./thread-title.js";
import type { ThreadRow, ThreadService } from "./threads.js";
import type { UserService } from "./users.js";

interface SessionTitleDeps {
  config?: AppConfig;
  providerRegistry?: ProviderRegistry;
  projectService?: ProjectService;
  userService?: UserService;
  ws?: WsControlPlane;
}

interface SessionTitleRequest {
  userId: string;
  prompt: string;
  providerId?: string;
  model?: string;
  selectedProvider?: CliProviderAdapter;
  workingDirectory?: string;
  routingSession?: { projectId: string | null; metadata: string | null };
  apiSignal?: AbortSignal;
  warn: (message: string, error: unknown) => void;
}

export async function generateSessionTitle(deps: SessionTitleDeps, request: SessionTitleRequest): Promise<string> {
  const { config, providerRegistry, projectService, userService, ws } = deps;
  const { userId, prompt, providerId, model, routingSession, apiSignal, warn } = request;
  if (providerId && providerId !== "jait") {
    try {
      const registered = providerRegistry?.getForUser(providerId, userId);
      const project = routingSession?.projectId ? projectService?.getById(routingSession.projectId, userId) : undefined;
      const nodeId = resolveChatNodeId(routingSession, project?.nodeId);
      let provider = request.selectedProvider ?? registered;
      if (!request.selectedProvider && nodeId !== "gateway") {
        const providerType = registered?.providerType ?? providerId;
        const node = ws?.getFsNodes().find((candidate) => candidate.id === nodeId && !candidate.isGateway);
        provider = ws && registered && ws.canAccessNode?.(nodeId, userId)
          && (!registered.executionNodeId || registered.executionNodeId === nodeId)
          && node?.providers?.includes(providerType)
          ? new RemoteCliProvider(ws, nodeId, providerId, providerType)
          : undefined;
      } else if (!request.selectedProvider && registered?.executionNodeId && registered.executionNodeId !== "gateway") {
        provider = undefined;
      }
      if (!provider) throw new Error(`Selected title provider ${providerId} is unavailable`);

      // Keep naming independent of the conversation and its tools.
      const titleSession = await provider.startSession({
        threadId: uuidv7(),
        workingDirectory: request.workingDirectory || project?.rootPath?.trim() || (nodeId === "gateway" ? process.cwd() : "."),
        mode: "supervised",
        model,
        mcpServers: [],
      });
      try {
        const title = normalizeGeneratedThreadTitle(await generateTitleViaTurn(provider, titleSession.id, prompt), "");
        if (!title) throw new Error("Title generation returned no usable title");
        return title;
      } finally {
        await provider.stopSession(titleSession.id).catch(error => warn("Failed to stop the title provider session", error));
      }
    } catch (error) {
      warn("Selected provider title turn failed — falling back to API title generation", error);
    }
  }

  if (!config) throw new Error("No API title provider configured");
  const settings = userService?.getSettings(userId);
  return generateTitleViaApi({
    task: prompt,
    config,
    apiKeys: settings?.apiKeys,
    model,
    jaitBackend: providerId === "jait" && (!settings?.jaitBackend || settings.jaitBackend === "openai")
      ? config.llmProvider
      : settings?.jaitBackend,
    signal: apiSignal,
  });
}

/** Both execution kinds own their own name. The storage adapter keeps the
 * legacy thread.title field distinct from the launching chat's name. */
interface NamingSession {
  kind: "chat" | "thread";
  name: string | null;
  /** Save only if the stored name still matches this snapshot. */
  renameIfUnchanged: (name: string) => boolean;
}

interface NamingOptions {
  prefix?: string;
  replaceDefault?: boolean;
}

export async function nameSession(
  deps: SessionTitleDeps,
  request: SessionTitleRequest,
  session: NamingSession,
  options: NamingOptions = {},
): Promise<boolean> {
  const current = session.name?.trim() ?? "";
  const bare = current.replace(/^\[.*?\]\s*/, "");
  const placeholder = session.kind === "thread"
    ? bare === "New Thread" || bare === "Generating title…"
    : current === "New Chat" || /^Session \d+$/.test(current);
  if (!request.prompt.trim() || (current && !options.replaceDefault && !placeholder)) return false;

  let title: string;
  let generated = true;
  try {
    title = await generateSessionTitle(deps, request);
  } catch (error) {
    request.warn("Session title generation failed — falling back to prompt-derived title", error);
    title = normalizeGeneratedThreadTitle(request.prompt, "");
    generated = false;
  }
  if (!title) return false;
  const saved = session.renameIfUnchanged(`${options.prefix ?? ""}${title}`.trim());
  return saved && generated;
}

export function nameThreadSession(
  deps: SessionTitleDeps & { threadService: ThreadService },
  thread: ThreadRow,
  request: SessionTitleRequest,
  publish: (updated: ThreadRow) => void,
  options?: NamingOptions,
): void {
  void nameSession(deps, request, {
    kind: "thread",
    name: thread.title,
    renameIfUnchanged(title) {
      const updated = deps.threadService.renameIfNamed(thread, title);
      if (updated) publish(updated);
      return !!updated;
    },
  }, options).catch(error => request.warn("Could not save session name", error));
}
