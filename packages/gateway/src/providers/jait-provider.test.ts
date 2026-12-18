import { beforeEach, describe, expect, it, vi } from "vitest";

const runAgentLoopMock = vi.hoisted(() => vi.fn());

vi.mock("../tools/index.js", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../tools/index.js")>()),
  runAgentLoop: runAgentLoopMock,
}));
import { ToolRegistry } from "../tools/registry.js";
import type { ToolContext } from "../tools/contracts.js";
import type { ProviderEvent } from "./contracts.js";
import { JaitProvider, prepareThreadFileInput } from "./jait-provider.js";

beforeEach(() => {
  runAgentLoopMock.mockReset();
});

describe("JaitProvider reasoning effort", () => {
  it("carries the session selection into the native agent loop", async () => {
    runAgentLoopMock.mockResolvedValueOnce({ content: "ok", executedToolCalls: [] });
    const provider = new JaitProvider({
      config: {
        openaiApiKey: "test",
        openaiBaseUrl: "http://localhost:11434/v1",
        openaiModel: "test",
        ollamaUrl: "http://localhost:11434",
        ollamaModel: "test",
        ollamaContextWindow: 0,
        agentMaxRounds: 0,
      } as any,
      threadService: { getById: () => ({ userId: "user-1" }) } as any,
      userService: {
        getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama" }),
      } as any,
    });

    const session = await provider.startSession({
      threadId: "thread-1",
      workingDirectory: "/repo-worktree",
      mode: "full-access",
      reasoningEffort: "high",
    });
    await provider.sendTurn(session.id, "test");

    expect(runAgentLoopMock).toHaveBeenCalledOnce();
    expect(runAgentLoopMock.mock.calls[0]?.[0]).toMatchObject({
      sessionId: session.id,
      toolSessionId: "thread-1",
      auth: { reasoningEffort: "high" },
    });
  });
});

describe("JaitProvider self-check output budget", () => {
  it.each([true, false])("applies the OpenRouter output cap when selfCheck=%s", async (selfCheck) => {
    runAgentLoopMock.mockResolvedValueOnce({ content: "ok", executedToolCalls: [] });
    const handoffAuthority = vi.fn(() => selfCheck ? { selfCheck: true } : undefined);
    const provider = new JaitProvider({
      config: { openaiBaseUrl: "https://openrouter.ai/api/v1", openaiModel: "deepseek/test" } as any,
      threadService: { getById: () => ({ userId: "user-1" }), handoffAuthority } as any,
      userService: {
        getSettings: () => ({ apiKeys: { OPENROUTER_API_KEY: "test-key" }, jaitBackend: "openrouter" }),
      } as any,
    });

    const session = await provider.startSession({ threadId: "thread-1", workingDirectory: "/repo-worktree" });
    await provider.sendTurn(session.id, "Check assigned work");

    expect(handoffAuthority).toHaveBeenCalledWith("user-1", "thread-1");
    expect(runAgentLoopMock).toHaveBeenCalledOnce();
    expect(runAgentLoopMock.mock.calls[0]?.[0].maxOutputTokens).toBe(selfCheck ? 4_096 : undefined);
  });
});

describe("JaitProvider context flow", () => {
  it("emits one bounded context snapshot after a long turn", async () => {
    const emitted: ProviderEvent[] = [];
    let serializedContextBytes = 0;
    runAgentLoopMock.mockImplementationOnce(async (options) => {
      for (let round = 1; round <= 40; round++) {
        options.onContext?.({
          round,
          createdAt: new Date().toISOString(),
          model: "test",
          messages: [{ role: "assistant", content: "x".repeat(8_000) }],
        });
      }
      return { content: "ok", executedToolCalls: [] };
    });
    const provider = new JaitProvider({
      config: {
        openaiApiKey: "test",
        openaiBaseUrl: "http://localhost:11434/v1",
        openaiModel: "test",
        ollamaUrl: "http://localhost:11434",
        ollamaModel: "test",
        ollamaContextWindow: 0,
        agentMaxRounds: 0,
      } as any,
      threadService: { getById: () => ({ userId: "user-1" }) } as any,
      userService: {
        getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama" }),
      } as any,
    });
    provider.onEvent((event) => {
      emitted.push(event);
      if (event.type === "activity" && event.kind === "context_flow") {
        serializedContextBytes += Buffer.byteLength(JSON.stringify(event), "utf8");
      }
    });

    const session = await provider.startSession({
      threadId: "thread-1",
      workingDirectory: "/repo-worktree",
      mode: "full-access",
    });
    await provider.sendTurn(session.id, "test");

    const contextEvents = emitted.filter(
      (event) => event.type === "activity" && event.kind === "context_flow",
    );
    expect(contextEvents).toHaveLength(1);
    expect(serializedContextBytes).toBeLessThan(500_000);
    expect(contextEvents[0]).toMatchObject({
      payload: {
        rounds: expect.arrayContaining([
          expect.objectContaining({ round: 1 }),
          expect.objectContaining({ round: 40 }),
        ]),
      },
    });
  });
});

describe("JaitProvider command sandboxing", () => {
  it("retries a failed stop once and ignores steering for retired turns", async () => {
    const stopContainer = vi.fn(async () => {}).mockRejectedValueOnce(new Error("busy"));
    const provider = new JaitProvider({ config: { openaiModel: "test", openaiBaseUrl: "https://example.test/v1" } as any, threadService: { getById: () => undefined } as any,
      sandboxManager: { startCommandSandbox: vi.fn(), stopContainer } });
    const session = await provider.startSession({ threadId: "retry", workingDirectory: "/repo", mode: "supervised" });
    const steer = vi.fn();
    const state = (provider as any).sessions.get(session.id);
    state.steering = { turnId: "current", steer };
    state.sandboxContainerName = "retry-container";
    expect(await provider.steerTurn(session.id, "update", "old")).toBe(false);
    expect(await provider.steerTurn(session.id, "update", "current")).toBe(true);
    expect(steer).toHaveBeenCalledTimes(1);
    provider.setRuntimeMode(session.id, "full-access");
    expect(state.session.runtimeMode).toBe("full-access");
    await provider.interruptTurn(session.id);
    expect(state.session.status).toBe("interrupted");
    await provider.stopSession(session.id);
    expect(await provider.steerTurn(session.id, "late")).toBe(false);
    await provider.reapIdleSandboxes();
    await provider.reapIdleSandboxes();
    expect(stopContainer.mock.calls).toEqual([["retry-container"], ["retry-container"]]);
  });

  it("stops the sandbox without waiting for an unresponsive tool turn", async () => {
    let release!: () => void;
    const currentTurn = new Promise<void>(resolve => { release = resolve; });
    const stopContainer = vi.fn(async () => {});
    const provider = new JaitProvider({ config: {} as any, threadService: {} as any,
      sandboxManager: { startCommandSandbox: vi.fn(), stopContainer } });
    const events: ProviderEvent[] = [];
    provider.onEvent(event => events.push(event));
    const abort = new AbortController();
    (provider as any).sessions.set("blocked-session", {
      session: { id: "blocked-session", status: "running" },
      currentTurn, currentTurnAbort: abort, sandboxContainerName: "blocked-sandbox",
    });
    const stop = provider.stopSession("blocked-session");
    try {
      const outcome = await Promise.race([stop.then(() => "stopped"), new Promise(resolve => setTimeout(() => resolve("blocked"), 100))]);
      expect(outcome).toBe("stopped");
      expect(abort.signal.aborted).toBe(true);
      expect(stopContainer).toHaveBeenCalledWith("blocked-sandbox");
      expect((provider as any).sessions.has("blocked-session")).toBe(false);
      (provider as any).emit({ type: "token", sessionId: "blocked-session", content: "late" });
      expect(events.map(event => event.type)).toEqual(["session.completed"]);
    } finally { release(); await stop; }
  });

  it("lazily starts a thread sandbox only when a command tool explicitly requests it", async () => {
    const starts: string[] = [];
    const stops: string[] = [];
    const executions: Array<{ toolName: string; input: unknown; context: ToolContext }> = [];
    const provider = new JaitProvider({
      config: {} as any,
      threadService: { getById: () => undefined } as any,
      toolRegistry: {} as any,
      sandboxManager: {
        startCommandSandbox: async (options) => {
          starts.push(options.projectRoot);
          return {
            containerName: "jait-agent-sb-test",
            projectRoot: options.projectRoot,
            sandboxProjectRoot: "/project",
          };
        },
        stopContainer: async (containerName) => {
          stops.push(containerName);
        },
      },
      toolExecutor: async (toolName, input, context) => {
        executions.push({ toolName, input, context });
        return { ok: true, message: "ok" };
      },
    });

    (provider as any).sessions.set("session-1", {
      session: {
        id: "session-1",
        providerId: "jait",
        threadId: "thread-1",
        status: "running",
        startedAt: "2026-05-03T00:00:00.000Z",
      },
      threadId: "thread-1",
      workingDirectory: "/repo-worktree",
      history: [],
    });

    await (provider as any).executeTool(
      "terminal.run",
      { command: "pwd", sandbox: true },
      "session-1",
      undefined,
      undefined,
      undefined,
      "/repo-worktree",
    );
    await (provider as any).executeTool(
      "execute",
      { command: "ls", explanation: "List files" },
      "session-1",
      undefined,
      undefined,
      undefined,
      "/repo-worktree",
    );

    expect(starts).toEqual(["/repo-worktree"]);
    expect(executions[0].input).toMatchObject({
      command: "pwd",
      sandbox: true,
    });
    expect(executions[0].context.sandboxContainerName).toBe("jait-agent-sb-test");
    // Without an explicit sandbox request the command runs host-side:
    // no sandbox is started and the input is passed through unchanged.
    expect(executions[1].input).toEqual({ command: "ls", explanation: "List files" });
    expect(executions[1].context.sandboxContainerName).toBeUndefined();

    await provider.stopSession("session-1");
    expect(stops).toEqual(["jait-agent-sb-test"]);
  });
});

describe("native thread execution regressions", () => {
  function setup(kind = "delivery") {
    const events: ProviderEvent[] = [];
    const executor = vi.fn(async (_name: string, _input: unknown, _context: ToolContext) => ({ ok: true, message: "Posted." }));
    const provider = new JaitProvider({
      config: { openaiBaseUrl: "http://localhost:11434/v1", openaiModel: "test", ollamaUrl: "http://localhost:11434", ollamaModel: "test", ollamaContextWindow: 0 } as any,
      userService: { getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama" }) } as any,
      threadService: { getById: () => ({ userId: "user-1", kind }) } as any,
      toolRegistry: new ToolRegistry(),
      toolExecutor: executor,
    });
    provider.onEvent(event => events.push(event));
    return { provider, events, executor };
  }

  it.each(["delivery", "delegation"])("allows progressing threads past 120 calls without a fixed ceiling: %s", async (kind) => {
    const { provider, events, executor } = setup(kind);
    executor.mockImplementation(async (_name, input: any) => ({ ok: true, message: `fact ${input.index}` }));
    runAgentLoopMock.mockImplementation(async (options, execute) => {
      expect(options.continuous).toBe(true);
      for (let index = 0; index < 125; index++) {
        await execute("file.read", { index }, options.sessionId, options.auth);
        if (options.abort.signal.aborted) break;
      }
      return { content: "done", executedToolCalls: [] };
    });
    const session = await provider.startSession({ threadId: "persistent-thread", workingDirectory: "/repo-worktree", mode: "full-access" });
    await provider.sendTurn(session.id, "Continue progressing");
    expect(executor).toHaveBeenCalledTimes(125);
    expect(events.filter(event => event.type === "turn.completed")).toHaveLength(1);
    await provider.sendTurn(session.id, "Continue the next item");
    expect(executor).toHaveBeenCalledTimes(250);
    expect(events.filter(event => event.type === "turn.completed")).toHaveLength(2);
  });

  it("resolves tool callers to the persistent thread, not a transient provider session", async () => {
    const { provider, executor } = setup();
    const session = await provider.startSession({ threadId: "persistent-thread", workingDirectory: "/tmp", mode: "supervised" });
    await (provider as any).executeTool("team.chat", { action: "send" }, session.id, { userId: "user-1" }, undefined, undefined, "/tmp");
    expect(executor.mock.calls[0]?.[2]).toMatchObject({ sessionId: "persistent-thread", threadId: "persistent-thread" });
  });

  it("does not emit successful completion after the loop reports quota exhaustion", async () => {
    runAgentLoopMock.mockImplementationOnce(async (options) => {
      options.onEvent({ type: "error", message: "Provider quota exhausted", status: 429 });
      return { content: "", executedToolCalls: [] };
    });
    const { provider, events } = setup();
    const session = await provider.startSession({ threadId: "persistent-thread", workingDirectory: "/tmp", mode: "supervised" });
    await provider.sendTurn(session.id, "Implement the fix");
    expect(events.filter(event => event.type === "turn.completed")).toHaveLength(0);
    expect(events).toContainEqual({ type: "session.error", sessionId: session.id, error: "Provider quota exhausted" });
  });
});


describe("late-bound tool registry (advertised set must match the executing registry)", () => {
  // The gateway constructs the registry twice and reassigns its variable: the
  // provider is built from the early instance while execution reads the late one.
  // Advertising schemas from the early registry offered the model tools that could
  // not run (`Unknown tool: agent.github`). The provider must read both from one
  // late-bound accessor.
  function registryStub(message: string, names: string[] = []) {
    return {
      execute: vi.fn(async () => ({ ok: true, message })),
      list: vi.fn(() => names.map(name => ({ name }))),
      listNames: vi.fn(() => names),
    } as any;
  }

  it("executes on the late registry, not the one captured at construction", async () => {
    const early = registryStub("early");
    const late = registryStub("late");
    const provider = new JaitProvider({
      config: {} as any,
      threadService: {} as any,
      toolRegistry: early,
      getToolRegistry: () => late,
    });

    const result = await (provider as any).executeTool(
      "agent.github", { action: "status" }, "session-1", undefined, undefined, undefined, "/tmp",
    );

    expect(late.execute).toHaveBeenCalledTimes(1);
    expect(early.execute).not.toHaveBeenCalled();
    expect(result).toEqual({ ok: true, message: "late" });
  });

  it("advertises the late registry, so its tool set matches what executes", async () => {
    runAgentLoopMock.mockResolvedValueOnce({ content: "ok", executedToolCalls: [] });
    const early = new ToolRegistry();
    const late = new ToolRegistry();
    // Core tier keeps the tool in the initial payload, mirroring the real drift:
    // tools registered on the late registry (agent.github, channel.send,
    // skills.manage) were advertised from the early one but executed on the late.
    early.register({ name: "early.only", description: "early build", tier: "core", parameters: { type: "object" } } as any);
    late.register({ name: "late.only", description: "late build", tier: "core", parameters: { type: "object" } } as any);

    const provider = new JaitProvider({
      config: {
        openaiApiKey: "test",
        openaiBaseUrl: "http://localhost:11434/v1",
        openaiModel: "test",
        ollamaUrl: "http://localhost:11434",
        ollamaModel: "test",
        ollamaContextWindow: 0,
        agentMaxRounds: 0,
      } as any,
      threadService: { getById: () => ({ userId: "user-1" }) } as any,
      userService: { getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama" }) } as any,
      toolRegistry: early,
      getToolRegistry: () => late,
    });

    const session = await provider.startSession({ threadId: "thread-1", workingDirectory: "/repo-worktree", mode: "full-access" });
    await provider.sendTurn(session.id, "status");

    const advertised = runAgentLoopMock.mock.calls[0]?.[0].toolSchemas as Array<{ function: { name: string } }>;
    const names = advertised.map(schema => schema.function.name);
    expect(names).toContain("late_only");
    expect(names).not.toContain("early_only");
  });

  it("falls back to the constructor registry when no accessor is supplied", async () => {
    const early = registryStub("early");
    const provider = new JaitProvider({ config: {} as any, threadService: {} as any, toolRegistry: early });

    const result = await (provider as any).executeTool(
      "agent.github", { action: "status" }, "session-1", undefined, undefined, undefined, "/tmp",
    );

    expect(early.execute).toHaveBeenCalledTimes(1);
    expect(result).toEqual({ ok: true, message: "early" });
  });

  it("reports unavailable only when neither registry exists", async () => {
    const provider = new JaitProvider({ config: {} as any, threadService: {} as any });
    const result = await (provider as any).executeTool(
      "agent.github", { action: "status" }, "session-1", undefined, undefined, undefined, "/tmp",
    );
    expect(result).toEqual({ ok: false, message: "Tool registry not available" });
  });
});

describe("JaitProvider turn lifecycle", () => {
  it("allows a continuation flushed from turn.completed to start the next turn", async () => {
    runAgentLoopMock.mockResolvedValue({ content: "ok", executedToolCalls: [] });
    const provider = new JaitProvider({
      config: {
        openaiApiKey: "test",
        openaiBaseUrl: "http://localhost:11434/v1",
        openaiModel: "test",
        ollamaUrl: "http://localhost:11434",
        ollamaModel: "test",
        ollamaContextWindow: 0,
        agentMaxRounds: 0,
      } as any,
      threadService: { getById: () => ({ userId: "user-1" }) } as any,
      userService: { getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama" }) } as any,
    });
    const session = await provider.startSession({
      threadId: "thread-1", workingDirectory: "/repo-worktree", mode: "full-access",
    });
    let continued: Promise<void> | undefined;
    let completions = 0;
    provider.onEvent((event) => {
      if (event.type === "turn.completed" && ++completions === 1) {
        continued = provider.sendTurn(session.id, "continue");
      }
    });
    await provider.sendTurn(session.id, "first");
    await continued;
    expect(runAgentLoopMock).toHaveBeenCalledTimes(2);
  });
});

describe("thread host file paths", () => {
  it("maps relative and sandbox paths into the active thread worktree", () => {
    expect(prepareThreadFileInput("file.read", { path: "src/parser.ts", limit: 20 }, "/tmp/delivery"))
      .toEqual({ path: "/tmp/delivery/src/parser.ts", limit: 20 });
    expect(prepareThreadFileInput("edit", { path: "/project/src/parser.ts" }, "/tmp/delivery"))
      .toEqual({ path: "/tmp/delivery/src/parser.ts" });
    expect(prepareThreadFileInput("file.read", { path: "/home/owner/skills/SKILL.md" }, "/tmp/delivery"))
      .toEqual({ path: "/home/owner/skills/SKILL.md" });
  });
  it("rejects traversal through relative and sandbox aliases", () => {
    expect(() => prepareThreadFileInput("file.write", { path: "../main/owned.ts" }, "/tmp/delivery")).toThrow("boundary");
    expect(() => prepareThreadFileInput("file.read", { path: "/project/../../etc/passwd" }, "/tmp/delivery")).toThrow("boundary");
  });
  it("remaps absolute main-repo paths into the thread worktree root", () => {
    expect(prepareThreadFileInput("file.read", { path: "/repo/packages/gateway/src/index.ts" }, "/tmp/worktree-1", "/repo"))
      .toEqual({ path: "/tmp/worktree-1/packages/gateway/src/index.ts" });
    expect(prepareThreadFileInput("file.read", { path: "/other/file.ts" }, "/tmp/worktree-1", "/repo"))
      .toEqual({ path: "/other/file.ts" });
  });
});

describe("JaitProvider thread safeguards", () => {
  it("filters chat-only LOOP_TOOL_NAMES out of thread disabledTools", async () => {
    runAgentLoopMock.mockResolvedValue({ content: "ok", executedToolCalls: [] });
    const provider = new JaitProvider({
      config: { openaiBaseUrl: "http://localhost:11434/v1", openaiModel: "test", ollamaUrl: "http://localhost:11434", ollamaModel: "test", ollamaContextWindow: 0, agentMaxRounds: 0 } as any,
      threadService: { getById: () => ({ userId: "user-1", kind: "delivery" }) } as any,
      userService: { getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama", disabledTools: ["web.search"] }) } as any,
    });
    const session = await provider.startSession({ threadId: "thread-loop-filter", workingDirectory: "/repo", mode: "full-access" });
    await provider.sendTurn(session.id, "Check status");
    const loopOptions = runAgentLoopMock.mock.calls.at(-1)?.[0];
    expect(loopOptions.disabledTools.has("loop.check")).toBe(true);
    expect(loopOptions.disabledTools.has("loop.goal")).toBe(true);
    expect(loopOptions.disabledTools.has("web.search")).toBe(true);
  });

  it("suppresses session.completed when disposed for gateway shutdown", async () => {
    const provider = new JaitProvider({
      config: { openaiBaseUrl: "http://localhost:11434/v1", openaiModel: "test", ollamaUrl: "http://localhost:11434", ollamaModel: "test", ollamaContextWindow: 0, agentMaxRounds: 0 } as any,
      threadService: { getById: () => ({ userId: "user-1", kind: "delivery" }) } as any,
      userService: { getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama" }) } as any,
    });
    const events: any[] = [];
    provider.onEvent(e => events.push(e));
    await provider.startSession({ threadId: "thread-shutdown", workingDirectory: "/repo", mode: "full-access" });
    await provider.dispose({ shutdown: true });
    expect(events.some(e => e.type === "session.completed")).toBe(false);
  });

  it("uses Docker sandbox by default when user defaultAgentSandbox is enabled unless sandbox: false is passed", async () => {
    const sandboxManager = {
      startCommandSandbox: vi.fn(async () => ({ containerName: "jait-agent-sb-default", projectRoot: "/repo", sandboxProjectRoot: "/project" })),
      stopContainer: vi.fn(async () => {}),
    };
    const executor = vi.fn(async () => ({ ok: true, message: "ok" }));
    const provider = new JaitProvider({
      config: { openaiBaseUrl: "http://localhost:11434/v1", openaiModel: "test", ollamaUrl: "http://localhost:11434", ollamaModel: "test", ollamaContextWindow: 0, agentMaxRounds: 0 } as any,
      threadService: { getById: () => ({ userId: "user-1", kind: "delivery" }) } as any,
      userService: { getSettings: () => ({ apiKeys: {}, jaitBackend: "ollama", defaultAgentSandbox: true }) } as any,
      toolRegistry: new ToolRegistry(),
      toolExecutor: executor,
      sandboxManager,
    });
    const session = await provider.startSession({ threadId: "thread-sb-default", workingDirectory: "/repo", mode: "full-access" });
    await (provider as any).executeTool("execute", { command: "echo hi" }, session.id, { userId: "user-1" }, undefined, undefined, "/repo");
    expect(sandboxManager.startCommandSandbox).toHaveBeenCalledTimes(1);
    expect(executor.mock.calls[0]?.[1]).toMatchObject({ command: "echo hi", sandbox: true });
    expect(executor.mock.calls[0]?.[2]).toMatchObject({ sandboxContainerName: "jait-agent-sb-default" });

    await (provider as any).executeTool("execute", { command: "echo host", sandbox: false }, session.id, { userId: "user-1" }, undefined, undefined, "/repo");
    expect(executor.mock.calls[1]?.[2]?.sandboxContainerName).toBeUndefined();
    await provider.dispose({ shutdown: true });
  });
});
