import { randomUUID } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AppConfig } from "../config.js";
import { collectProviderTurnText } from "../providers/collect-turn-text.js";
import type { ProviderRegistry } from "../providers/registry.js";
import { routeAuto, type AutoUsageSources } from "../services/auto-provider.js";
import { callJaitLlmCompletion, resolveJaitLlmConfig } from "../services/jait-llm.js";
import type { UserService } from "../services/users.js";

export type MeetingCompletion = (messages: { role: string; content: string }[], summary: boolean, signal: AbortSignal) => Promise<string>;

export function meetingProvider(config: AppConfig, users: UserService, deps: AutoUsageSources & { providerRegistry?: ProviderRegistry }) {
  return (userId: string): MeetingCompletion => {
    const { chatProvider, selectedModel, apiKeys, jaitBackend } = users.getSettings(userId);
    const registry = deps.providerRegistry;
    async function select(signal: AbortSignal) {
      if (chatProvider !== "auto") return { providerId: chatProvider, model: chatProvider === "jait" ? selectedModel || undefined : undefined, jaitBackend };
      if (!registry) throw new Error("Chat providers unavailable");
      return routeAuto({ config, registry, apiKeys, userId, signal, task: "Answer questions and summarize a meeting transcript",
        providerUsageService: deps.providerUsageService, providerAccountService: deps.providerAccountService });
    }
    let selection: ReturnType<typeof select> | undefined;
    return async (messages, summary, signal) => {
      const { providerId, model, jaitBackend: backend } = await (selection ??= select(signal));
      signal.throwIfAborted();
      if (providerId === "jait") {
        const llm = resolveJaitLlmConfig({ config, apiKeys, requestedModel: model, jaitBackend: backend, strictModel: !!model });
        return callJaitLlmCompletion(llm, messages, { signal, requireComplete: true, maxTokens: summary ? 1000 : 2000, temperature: summary ? 0.2 : 0.3 });
      }
      const adapter = registry?.getForUser(providerId, userId);
      if (!adapter) throw new Error("Meeting chat provider unavailable");
      const workingDirectory = await mkdtemp(join(tmpdir(), "jait-meeting-"));
      try {
        const session = await adapter.startSession({ threadId: randomUUID(), workingDirectory, mode: "supervised", model, mcpServers: [] });
        try {
          signal.throwIfAborted();
          const prompt = `${messages[0]!.content}\nReturn only the requested text. Never use tools.\n${JSON.stringify(messages.slice(1))}`;
          return await collectProviderTurnText(adapter, session.id, prompt, 240_000, signal);
        } finally {
          await adapter.stopSession(session.id);
        }
      } finally {
        await rm(workingDirectory, { recursive: true, force: true });
      }
    };
  };
}
