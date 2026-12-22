import { expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import type { CliProviderAdapter, ProviderEvent } from "../providers/contracts.js";
import { ProviderRegistry } from "../providers/registry.js";
import type { UserService } from "../services/users.js";
import { MeetingEndpoints } from "./endpoints.js";
import { meetingProvider } from "./provider.js";

it("uses the owner's CLI account for questions and notes without inheriting a Jait backend model", async () => {
  const users = { getSettings: () => ({ chatProvider: "account", selectedModel: "old-backend-model" }) } as unknown as UserService;
  const registry = new ProviderRegistry();
  let emit: (event: ProviderEvent) => void;
  const startSession = vi.fn(async () => ({ id: "turn" }));
  const stopSession = vi.fn(async () => {});
  const sendTurn = vi.fn(async (sessionId: string, prompt: string) => {
    emit({ type: "token", sessionId, content: prompt.includes("notesSoFar") ? "## Summary" : "Friday" });
    emit({ type: "turn.completed", sessionId });
  });
  const get = vi.spyOn(registry, "getForUser").mockReturnValue({ startSession, stopSession, sendTurn,
    onEvent(listener: typeof emit) { emit = listener; return () => {}; },
  } as unknown as CliProviderAdapter);
  const provider = meetingProvider(loadConfig(), users, { providerRegistry: registry });
  const endpoints = new MeetingEndpoints({ parakeetUrl: "", obsidianUrl: "", obsidianVault: "", obsidianToken: "" }, undefined, provider("owner"));
  expect(await endpoints.ask("Ship Friday", [], "When?")).toBe("Friday");
  expect(await endpoints.summarize("Ship Friday")).toBe("## Summary");
  expect(get).toHaveBeenCalledWith("account", "owner");
  expect(startSession).toHaveBeenCalledWith(expect.objectContaining({ model: undefined, mode: "supervised", mcpServers: [] }));
  expect(stopSession).toHaveBeenCalledTimes(2);
});
