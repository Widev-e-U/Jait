import { afterEach, describe, expect, it, vi } from "vitest";
import { loadConfig } from "../../config.js";
import { ToolRegistry } from "../../tools/registry.js";
import type { UserService } from "../users.js";
import { AbandonedTurnError, runInProcessAgent } from "./in-process-agent.js";

const settings = {
  chatProvider: "jait", jaitBackend: "openai", selectedModel: "fixture-model",
  apiKeys: { OPENAI_API_KEY: "owner-key", OPENAI_BASE_URL: "https://fixture.example.test/v1" },
} as unknown as ReturnType<UserService["getSettings"]>;

function request(signal: AbortSignal) {
  return {
    userId: "owner", runId: "run", attemptId: "attempt", prompt: "do it", description: "Workflow task",
    claims: { reads: [], writes: [] }, workspace: null, tools: [], repositoryRoot: null, signal,
  };
}

afterEach(() => vi.unstubAllGlobals());

describe("in-process agent turn", () => {
  it("is abandoned after its grace period when a stopped model request never ends, so the slot is released", async () => {
    // A provider client that ignores the abort signal entirely.
    vi.stubGlobal("fetch", vi.fn(() => new Promise(() => undefined)));
    const controller = new AbortController();
    const turn = runInProcessAgent(
      { config: loadConfig(), users: { getSettings: () => settings }, toolRegistry: new ToolRegistry(), abandonAfterMs: 50 },
      request(controller.signal),
    );
    const settled = expect(turn).rejects.toBeInstanceOf(AbandonedTurnError);
    await new Promise((resolve) => setTimeout(resolve, 20));
    controller.abort(new Error("halted"));
    await settled;
  });

  it("refuses tools without the consent-aware executor and code-graph tools without a repository", async () => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const deps = { config: loadConfig(), users: { getSettings: () => settings }, toolRegistry: new ToolRegistry() };
    const signal = new AbortController().signal;
    await expect(runInProcessAgent(deps, { ...request(signal), tools: ["web.search"] })).rejects.toThrow(/consent-aware/);
    await expect(runInProcessAgent({ ...deps, toolExecutor: vi.fn() }, { ...request(signal), tools: ["codegraph.query"] }))
      .rejects.toThrow(/repository checkout/);
    expect(fetch).not.toHaveBeenCalled();
  });
});
