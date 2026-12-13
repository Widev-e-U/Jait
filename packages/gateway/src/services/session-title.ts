import { resolveChatNodeId } from "@jait/shared";
import type { AppConfig } from "../config.js";
import { uuidv7 } from "../db/uuidv7.js";
import type { ProviderRegistry } from "../providers/registry.js";
import { RemoteCliProvider } from "../providers/remote-cli-provider.js";
import type { WsControlPlane } from "../ws.js";
import type { ProjectService } from "./projects.js";
import { generateTitleViaApi, generateTitleViaTurn, normalizeGeneratedThreadTitle } from "./thread-title.js";
import type { UserService } from "./users.js";

interface SessionTitleDeps {
  config: AppConfig;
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
      let provider = registered;
      if (nodeId !== "gateway") {
        const providerType = registered?.providerType ?? providerId;
        const node = ws?.getFsNodes().find((candidate) => candidate.id === nodeId && !candidate.isGateway);
        provider = ws && registered && ws.canAccessNode?.(nodeId, userId)
          && (!registered.executionNodeId || registered.executionNodeId === nodeId)
          && node?.providers?.includes(providerType)
          ? new RemoteCliProvider(ws, nodeId, providerId, providerType)
          : undefined;
      } else if (registered?.executionNodeId && registered.executionNodeId !== "gateway") {
        provider = undefined;
      }
      if (!provider) throw new Error(`Selected title provider ${providerId} is unavailable`);

      // Keep naming independent of the conversation and its tools.
      const titleSession = await provider.startSession({
        threadId: uuidv7(),
        workingDirectory: project?.rootPath?.trim() || (nodeId === "gateway" ? process.cwd() : "."),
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
