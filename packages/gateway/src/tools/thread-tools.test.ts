import { EventEmitter } from "node:events";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { openDatabase, migrateDatabase } from "../db/index.js";
import type {
  CliProviderAdapter,
  ProviderEvent,
  ProviderId,
  ProviderInfo,
  ProviderSession,
  StartSessionOptions,
} from "../providers/contracts.js";
import type { GitStepResult } from "../services/git.js";
import { ProviderUsageService } from "../services/provider-usage.js";
import { ProviderRegistry } from "../providers/registry.js";
import { SessionStateService } from "../services/session-state.js";
import { SessionService } from "../services/sessions.js";
import { ThreadService } from "../services/threads.js";
import { UserService } from "../services/users.js";
import { SkillRegistry } from "../skills/index.js";
import { SurfaceRegistry } from "../surfaces/registry.js";
import { createToolRegistry } from "./index.js";
import { createThreadControlTool } from "./thread-tools.js";

class MockThreadProvider implements CliProviderAdapter {
  readonly info: ProviderInfo;
  lastStartOptions: StartSessionOptions | null = null;
  readonly stopSession = vi.fn(async (): Promise<void> => {
    return;
  });
  readonly sendTurn = vi.fn(async (): Promise<void> => {
    return;
  });
  readonly hasSession = vi.fn((_sessionId: string): boolean => true);
  readonly listModels = vi.fn(async (): Promise<Array<{ id: string; name: string }>> => []);

  constructor(readonly id: "jait" | "codex" | "claude-code" = "jait") {
    this.info = {
      id,
      name: `Mock ${id}`,
      description: "Test provider",
      available: true,
      modes: ["full-access", "supervised"],
    };
  }

  private emitter = new EventEmitter();

  async checkAvailability(): Promise<boolean> {
    return true;
  }

  async startSession(options: StartSessionOptions): Promise<ProviderSession> {
    this.lastStartOptions = options;
    const sessionId = options.mode === "supervised" ? "mock-title" : "mock-session-1";
    this.emitter.emit("event", { type: "session.started", sessionId } satisfies ProviderEvent);
    return {
      id: sessionId,
      providerId: this.id,
      threadId: options.threadId,
      status: "running",
      runtimeMode: options.mode,
      startedAt: new Date().toISOString(),
    };
  }

  async interruptTurn(): Promise<void> {
    return;
  }

  async respondToApproval(): Promise<void> {
    return;
  }

  emit(event: ProviderEvent): void {
    this.emitter.emit("event", event);
  }

  onEvent(handler: (event: ProviderEvent) => void): () => void {
    this.emitter.on("event", handler);
    return () => this.emitter.off("event", handler);
  }
}

function makeContext(
  userId = "user-1",
  overrides: Partial<{
    providerId: ProviderId;
    model: string;
    runtimeMode: "full-access" | "supervised";
    requestedBy: string;
  }> = {},
) {
  return {
    sessionId: "s-thread-tools",
    actionId: "a-thread-tools",
    projectRoot: process.cwd(),
    requestedBy: overrides.requestedBy ?? "test",
    userId,
    providerId: overrides.providerId,
    model: overrides.model,
    runtimeMode: overrides.runtimeMode,
  };
}

function createSelectedProviderContext(
  db: Awaited<ReturnType<typeof openDatabase>>["db"],
  providerId: "jait" | "codex" | "claude-code",
  options: { model?: string; reasoningEffort?: string; runtimeMode?: "full-access" | "supervised" } = {},
) {
  const userService = new UserService(db);
  const user = userService.createUser(`user-${providerId}-${Math.random()}`, "password");
  userService.updateSettings(user.id, { chatProvider: providerId });

  const sessionState = new SessionStateService(db);
  const state: Record<string, unknown> = {};
  if (options.runtimeMode) {
    state["chat.providerRuntimeMode"] = options.runtimeMode;
  }
  if (options.model) {
    state["chat.cliModels"] = { [providerId]: options.model };
  }
  if (options.reasoningEffort) {
    state["chat.reasoningEffort"] = options.reasoningEffort;
  }
  if (Object.keys(state).length > 0) {
    sessionState.set("s-thread-tools", state);
  }

  return {
    userService,
    sessionState,
    context: makeContext(user.id),
  };
}

describe("thread.control tool", () => {
  it("keeps private responsibility threads out of provider restarts and activity reads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const threadService = new ThreadService(db);
      const thread = threadService.createSelfCheck({ userId: context.userId, providerId: "jait", title: "Private", general: true });
      const tool = createThreadControlTool({ threadService, providerRegistry: new ProviderRegistry(), userService, sessionState });
      for (const action of ["activities", "start", "send"] as const) {
        expect(await tool.execute({ action, threadId: thread.id, prompt: "Continue" }, context))
          .toMatchObject({ ok: false, message: "Thread not found." });
      }
    } finally { sqlite.close(); }
  });

  it("links scheduled agent runs to an owned profile and pins its skills", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));
      const threadService = new ThreadService(db);
      threadService.savePersonaAgent(context.userId, { id: "researcher", name: "Researcher" });
      const tool = createThreadControlTool({ threadService, providerRegistry, userService, sessionState });

      const created = await tool.execute({
        action: "create", prompt: "Write a report", providerId: "codex",
        personaAgentId: "researcher", skillIds: ["research"], kind: "delivery",
      }, { ...context, requestedBy: "scheduler" });
      expect(created.ok).toBe(true);
      const thread = (created.data as { thread: { id: string } }).thread;
      expect(threadService.getById(thread.id)).toMatchObject({ personaAgentId: "researcher", skillIds: ["research"] });

      const denied = await tool.execute({
        action: "create", prompt: "Write a report", providerId: "codex", personaAgentId: "researcher",
      }, makeContext("another-user", { providerId: "codex", requestedBy: "scheduler" }));
      expect(denied.ok).toBe(false);
      expect(denied.message).toBe("Agent profile not found.");
    } finally { sqlite.close(); }
  });

  it("keeps a self-check's identity, tool limits and project on its new threads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      threadService.savePersonaAgent("user-1", { id: "agent-1", name: "Verifier", allowedTools: ["thread.control", "file.read"] });
      threadService.savePersonaAgent("user-1", { id: "agent-2", name: "Reviewer" });
      const parent = threadService.createSelfCheck({
        userId: "user-1", personaAgentId: "agent-1", providerId: "jait", title: "Self-check",
        workingDirectory: process.cwd(), allowedTools: ["thread.control"],
      });
      const context = { ...makeContext("user-1", { runtimeMode: "full-access" }), sessionId: parent.id, threadId: parent.id };
      const providers = new ProviderRegistry();
      const worker = new MockThreadProvider("jait");
      providers.register(worker);
      providers.register(new MockThreadProvider("codex"));
      const tool = createThreadControlTool({ threadService, providerRegistry: providers });
      const spec = { title: "Verify", prompt: "Verify assigned work", providerId: "jait", model: "test-model" };

      expect(await tool.execute({ action: "create_many", threads: [spec, { ...spec, workingDirectory: ".." }] }, context))
        .toMatchObject({ ok: false, message: "New agent work must stay in the current project." });
      expect(await tool.execute({ action: "create", ...spec, personaAgentId: "agent-2" }, context)).toMatchObject({ ok: false });
      expect(await tool.execute({ action: "create", ...spec, providerId: "codex" }, context)).toMatchObject({ ok: false });
      expect(threadService.list("user-1")).toHaveLength(1);

      const result = await tool.execute({ action: "create_many", threads: [spec, { ...spec, title: "Review" }] }, context);
      expect(result.ok).toBe(true);
      const { threads } = result.data as { threads: Array<{ id: string }> };
      expect(threads).toHaveLength(2);
      for (const child of threads) {
        expect(child).toMatchObject({ personaAgentId: "agent-1", sessionId: parent.id, workingDirectory: parent.workingDirectory });
        expect(threadService.handoffAuthority("user-1", child.id)).toMatchObject({
          allowedTools: ["thread.control", "team.chat", "todo", "tools.search", "jait.catalog"],
          consentSessionId: parent.id, selfCheck: true,
        });
      }
      const childId = threads[0]!.id;
      expect(await tool.execute({ action: "update", threadId: childId, workingDirectory: ".." }, context)).toMatchObject({ ok: false });
      expect(await tool.execute({ action: "start", threadId: childId, prompt: spec.prompt, providerId: "codex", model: spec.model }, context))
        .toMatchObject({ ok: false, message: "This provider cannot enforce the agent thread's tool limits." });
      expect(await tool.execute({ action: "start", threadId: childId, prompt: spec.prompt }, context)).toMatchObject({ ok: true });
      expect(worker.lastStartOptions).toMatchObject({ threadId: childId, workingDirectory: parent.workingDirectory });
    } finally { sqlite.close(); }
  });

  it("starts and follows up on a scoped Thread's own child without expanding its grant", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      threadService.savePersonaAgent("user-1", { id: "agent-1", name: "Verifier" });
      const grant = {
        runtimeMode: "supervised" as const,
        consentSessionId: "origin-chat",
        allowedTools: ["thread.control", "file.read"],
        personaAgentId: "agent-1",
        projectRoot: process.cwd(),
      };
      const spec = { title: "Verify", prompt: "Check the patch", providerId: "jait" as const, model: "test-model" };
      const parent = threadService.createFromAgent({
        ...spec, userId: "user-1", workingDirectory: grant.projectRoot, personaAgentId: grant.personaAgentId,
      }, grant);
      const outside = threadService.create({ ...spec, userId: "user-1", workingDirectory: grant.projectRoot });
      const strongerChild = threadService.createFromAgent({
        ...spec, userId: "user-1", sessionId: parent.id, workingDirectory: grant.projectRoot, personaAgentId: grant.personaAgentId,
      }, { ...grant, allowedTools: [...grant.allowedTools, "terminal.run"] });
      const context = {
        ...makeContext("user-1", { runtimeMode: "supervised" }),
        sessionId: parent.id, threadId: parent.id, consentSessionId: grant.consentSessionId, supervisedTeamHandoff: true,
      };
      const providers = new ProviderRegistry();
      const worker = new MockThreadProvider("jait");
      providers.register(worker);
      providers.register(new MockThreadProvider("codex"));
      const tool = createThreadControlTool({ threadService, providerRegistry: providers });

      expect(await tool.execute({ action: "start", threadId: outside.id, prompt: spec.prompt }, context)).toMatchObject({ ok: false });
      expect(await tool.execute({ action: "send", threadId: outside.id, prompt: spec.prompt }, context)).toMatchObject({ ok: false });
      expect(await tool.execute({ action: "start", threadId: strongerChild.id, prompt: spec.prompt }, context)).toMatchObject({ ok: false });
      expect(await tool.execute({ ...spec, action: "create", start: true, providerId: "codex" }, context)).toMatchObject({ ok: false });
      expect(await tool.execute({ ...spec, action: "create", start: true, workingDirectory: ".." }, context)).toMatchObject({ ok: false });
      const result = await tool.execute({ ...spec, action: "create", kind: "delivery", branch: "verification-branch", start: true }, context);
      expect(result.ok).toBe(true);
      const child = (result.data as { thread: { id: string } }).thread;
      expect(threadService.getById(child.id)).toMatchObject({
        sessionId: parent.id, personaAgentId: grant.personaAgentId, workingDirectory: grant.projectRoot,
      });
      expect(threadService.handoffAuthority("user-1", child.id)).toMatchObject({
        runtimeMode: "supervised", allowedTools: grant.allowedTools, consentSessionId: grant.consentSessionId,
      });
      expect(worker.lastStartOptions).toMatchObject({ threadId: child.id, workingDirectory: grant.projectRoot });
      expect(await tool.execute({ action: "send", threadId: child.id, prompt: "Check the result" }, context)).toMatchObject({ ok: true });
    } finally { sqlite.close(); }
  });

  it("refuses to manage a child outside the parent Thread's current workspace", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      threadService.savePersonaAgent("user-1", { id: "agent-1", name: "Verifier", allowedTools: ["thread.control", "file.read"] });
      const projectA = fileURLToPath(new URL("../../", import.meta.url));
      const projectB = fileURLToPath(new URL("../../../shared", import.meta.url));
      const spec = { title: "Verify project A", prompt: "Check the patch", providerId: "jait" as const, model: "test-model" };
      const parent = threadService.create({
        ...spec, userId: "user-1", workingDirectory: projectA, personaAgentId: "agent-1",
      });
      const owner = makeContext("user-1", { runtimeMode: "full-access" });
      const context = { ...owner, sessionId: parent.id, threadId: parent.id, projectRoot: projectA };
      const providers = new ProviderRegistry();
      const worker = new MockThreadProvider("jait");
      providers.register(worker);
      const tool = createThreadControlTool({ threadService, providerRegistry: providers });

      const created = await tool.execute({ ...spec, action: "create" }, context);
      expect(created.ok).toBe(true);
      const child = (created.data as { thread: { id: string } }).thread;
      expect((await tool.execute({ action: "update", threadId: child.id, title: "In scope" }, context)).ok).toBe(true);

      expect((await tool.execute({ action: "update", threadId: parent.id, workingDirectory: projectB }, owner)).ok).toBe(true);
      const newSpec = { ...spec, title: "Verify project B" };
      const staleWorkspace = { ok: false, message: "This Thread's active workspace no longer matches its recorded workspace." };
      expect(await tool.execute({ ...newSpec, action: "create" }, context)).toMatchObject(staleWorkspace);
      expect(await tool.execute({ action: "create_many", threads: [newSpec] }, context)).toMatchObject(staleWorkspace);

      const currentContext = { ...context, projectRoot: projectB };
      const current = await tool.execute({ ...newSpec, action: "create" }, currentContext);
      expect(current.ok).toBe(true);
      const currentChild = (current.data as { thread: { id: string } }).thread;
      const staleCalls = [
        { action: "start" as const, prompt: spec.prompt },
        { action: "send" as const, prompt: spec.prompt },
        { action: "update" as const, title: "Out of scope" },
      ];
      for (const call of staleCalls) {
        for (const threadId of [child.id, currentChild.id]) {
          expect(await tool.execute({ ...call, threadId }, context)).toMatchObject({
            ok: false, message: "This Thread can only manage child Threads within its granted scope.",
          });
        }
      }
      expect((await tool.execute({ action: "update", threadId: currentChild.id, title: "Current scope" }, currentContext)).ok).toBe(true);
      expect(threadService.getById(child.id)?.title).toBe("In scope");
      expect(worker.lastStartOptions).toBeNull();
      expect(worker.sendTurn).not.toHaveBeenCalled();
    } finally { sqlite.close(); }
  });

  it("uses the saved agent chat's recorded workspace rather than the request's project override", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      threadService.savePersonaAgent("user-1", { id: "agent-1", name: "Verifier" });
      const sessions = new SessionService(db);
      const source = sessions.create({ userId: "user-1", name: "Agent chat", projectPath: process.cwd() });
      const providers = new ProviderRegistry();
      providers.register(new MockThreadProvider("jait"));
      const tool = createThreadControlTool({ threadService, providerRegistry: providers, sessionService: sessions });
      const context = {
        ...makeContext("user-1", { runtimeMode: "full-access" }), sessionId: source.id,
        personaAgentId: "agent-1", projectRoot: "/",
      };
      const spec = { action: "create" as const, prompt: "Verify assigned work", providerId: "jait" };
      expect(await tool.execute({ ...spec, workingDirectory: "/" }, context))
        .toMatchObject({ ok: false, message: "New agent work must stay in the current project." });
      expect(await tool.execute(spec, context)).toMatchObject({
        ok: true, data: { thread: { personaAgentId: "agent-1", workingDirectory: source.projectPath } },
      });
    } finally { sqlite.close(); }
  });

  it("creates and starts a thread in one call", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(
        db,
        "codex",
        { reasoningEffort: "high" },
      );
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Run tests",
          start: true,
          message: "bun run test",
        },
        context,
      );

      expect(result.ok).toBe(true);
      expect(result.message).toBe("Thread created and started");
      const data = result.data as {
        thread: { providerSessionId: string | null; reasoningEffort: string | null; status: string };
      };
      expect(data.thread.providerSessionId).toBe("mock-session-1");
      expect(data.thread.reasoningEffort).toBe("high");
      expect(data.thread.status).toBe("running");
      expect(provider.lastStartOptions?.reasoningEffort).toBe("high");
    } finally {
      sqlite.close();
    }
  });

  it("rejects creating a thread without a prompt", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          title: "No prompt",
        },
        context,
      );

      expect(result.ok).toBe(false);
      expect(result.message).toBe("create requires non-empty `prompt`.");
    } finally {
      sqlite.close();
    }
  });

  it("accepts prompt as the clearer alias for message", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Prompt alias",
          start: true,
          prompt: "inspect ui",
        },
        context,
      );

      expect(result.ok).toBe(true);
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", "inspect ui", undefined);
    } finally {
      sqlite.close();
    }
  });

  it("persists streamed assistant text for thread.control-started turns", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async (sessionId) => {
        provider.emit({ type: "token", sessionId, content: "I checked the " });
        provider.emit({ type: "token", sessionId, content: "thread state." });
        provider.emit({ type: "tool.start", sessionId, tool: "read_file", args: { path: "apps/web/src/App.tsx" }, callId: "call-1" });
        provider.emit({ type: "tool.result", sessionId, tool: "read_file", ok: true, message: "ok", callId: "call-1" });
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Token thread",
          start: true,
          prompt: "inspect ui",
        },
        context,
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { id: string } };
      const activities = threadService.getActivities(data.thread.id);
      expect(activities).toEqual(expect.arrayContaining([
        expect.objectContaining({
          kind: "message",
          summary: "I checked the thread state.",
          payload: expect.objectContaining({
            role: "assistant",
            content: "I checked the thread state.",
          }),
        }),
        expect.objectContaining({
          kind: "tool.start",
        }),
      ]));
    } finally {
      sqlite.close();
    }
  });

  it("detaches scheduler-started turns so cron jobs do not block on long provider runs", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async () => new Promise<void>(() => {}));
      providerRegistry.register(provider);

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Cron task",
          kind: "delivery",
          start: true,
          prompt: "run scheduled quality task",
        },
        { ...context, requestedBy: "scheduler" },
      );

      expect(result.ok).toBe(true);
      expect(result.message).toBe("Thread created and started");
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", "run scheduled quality task", undefined);
      const data = result.data as { thread: { status: string; providerSessionId: string | null } };
      expect(data.thread.status).toBe("running");
      expect(data.thread.providerSessionId).toBe("mock-session-1");
    } finally {
      sqlite.close();
    }
  });

  it("checks scheduled job provider limits before creating a thread", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.listModels.mockRejectedValueOnce(new Error("usage limit reached"));
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Cron task",
          kind: "delivery",
          start: true,
          prompt: "run scheduled quality task",
        },
        { ...context, requestedBy: "scheduler" },
      );

      expect(result.ok).toBe(false);
      expect(result.message).toContain("did not pass scheduled job preflight before thread creation");
      expect(result.message).toContain("usage limit reached");
      expect(threadService.list(context.userId)).toHaveLength(0);
      expect(provider.sendTurn).not.toHaveBeenCalled();
    } finally {
      sqlite.close();
    }
  });

  it("auto-completes scheduler-started delivery threads after their first turn", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async () => {
        provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Cron task",
          kind: "delivery",
          start: true,
          prompt: "run scheduled quality task",
        },
        { ...context, requestedBy: "scheduler" },
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { id: string; status: string; providerSessionId: string | null } };
      expect(data.thread.status).toBe("completed");
      expect(data.thread.providerSessionId).toBeNull();
      expect(provider.stopSession).toHaveBeenCalledWith("mock-session-1");
      expect(threadService.getById(data.thread.id)?.status).toBe("completed");
    } finally {
      sqlite.close();
    }
  });

  it.each([true, false])("keeps work running after a failed title turn (renamed: %s)", async renamed => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);
      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({ threadService, providerRegistry, userService, sessionState });
      const result = await tool.execute({
        action: "create", providerId: "codex", model: "gpt-5-codex", kind: "delivery",
        start: true, prompt: "Check the release", detach: true,
      }, { ...context, requestedBy: "scheduler" });
      const { thread } = result.data as { thread: { id: string } };
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", "Check the release", undefined);
      if (renamed) threadService.update(thread.id, { title: "My name" });
      provider.emit({ type: "tool.start", sessionId: "mock-title", tool: "search", args: {} });
      await vi.waitFor(() => expect(warn).toHaveBeenCalledWith(expect.stringContaining("prompt-derived"), thread.id, expect.any(Error)));
      expect(provider.stopSession).toHaveBeenCalledExactlyOnceWith("mock-title");
      expect(threadService.getById(thread.id)).toMatchObject({
        title: renamed ? "My name" : "Check the release", status: "running", providerSessionId: "mock-session-1",
      });
      expect(threadService.getActivities(thread.id).map(a => a.kind)).toEqual(["message"]);
    } finally {
      warn.mockRestore();
      sqlite.close();
    }
  });

  it("generates scheduler-created delivery thread titles from the prompt when no title is provided", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async (sessionId, prompt) => {
        if (prompt.includes("Reply with ONLY a short task title")) {
          provider.emit({ type: "message", sessionId, role: "assistant", content: "Nightly Quality Sweep" });
          provider.emit({ type: "turn.completed", sessionId });
        }
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          kind: "delivery",
          start: true,
          prompt: "run scheduled quality task",
        },
        { ...context, requestedBy: "scheduler" },
      );

      expect(result.ok).toBe(true);
      expect(provider.sendTurn).toHaveBeenCalledTimes(2);
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", "run scheduled quality task", undefined);
      const data = result.data as { thread: { id: string } };
      await vi.waitFor(() => expect(threadService.getById(data.thread.id)?.title).toBe("Nightly Quality Sweep"));
    } finally {
      sqlite.close();
    }
  });

  it("generates scheduler-created delivery thread titles when the job uses the default rotation title", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async (sessionId, prompt) => {
        if (prompt.includes("Reply with ONLY a short task title")) {
          provider.emit({ type: "message", sessionId, role: "assistant", content: "Focused Regression Coverage" });
          provider.emit({ type: "turn.completed", sessionId });
        }
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Jait code quality rotation",
          kind: "delivery",
          start: true,
          prompt: "add targeted regression coverage for thread title generation",
        },
        { ...context, requestedBy: "scheduler" },
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { id: string } };
      await vi.waitFor(() => expect(threadService.getById(data.thread.id)?.title).toBe("Focused Regression Coverage"));
    } finally {
      sqlite.close();
    }
  });

  it("creates a managed worktree branch for scheduler-created delivery threads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async () => new Promise<void>(() => {}));
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const createWorktree = vi.fn(async (_cwd: string, _baseBranch: string, newBranch: string) => ({
        path: `/tmp/jait-worktrees/${newBranch.replace(/\//g, "-")}`,
        branch: newBranch,
      }));
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
        gitService: {
          runStackedAction: async (): Promise<GitStepResult> => ({
            commit: { status: "skipped_no_changes" },
            push: { status: "skipped_not_requested" },
            branch: { status: "skipped_not_requested" },
            pr: { status: "skipped_not_requested" },
          }),
          isRepo: async () => true,
          getPreferredRemote: async () => "origin",
          getRemoteUrl: async () => "git@github.com:Widev-e-U/Jait.git",
          resolveDefaultBranch: async () => "main",
          createWorktree,
        },
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Cron task",
          kind: "delivery",
          workingDirectory: process.cwd(),
          start: true,
          prompt: "run scheduled quality task",
        },
        { ...context, requestedBy: "scheduler" },
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { id: string; branch: string | null; workingDirectory: string | null } };
      expect(data.thread.branch).toMatch(/^jait\/[0-9a-f]{8}$/);
      expect(data.thread.workingDirectory).toBe(`/tmp/jait-worktrees/${data.thread.branch!.replace(/\//g, "-")}`);
      expect(createWorktree).toHaveBeenCalledWith(process.cwd(), "main", data.thread.branch, undefined, { fastPath: true });
      expect(threadService.getById(data.thread.id)?.workingDirectory).toBe(data.thread.workingDirectory);
    } finally {
      sqlite.close();
    }
  });

  it("uses an explicit provider override when scheduler-created thread jobs include one", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "jait");
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));
      providerRegistry.register(new MockThreadProvider("jait"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          model: "gpt-5-codex",
          title: "Cron provider override",
          kind: "delivery",
          providerId: "codex",
          start: true,
          prompt: "run scheduled task",
        },
        { ...context, requestedBy: "scheduler" },
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { providerId: string } };
      expect(data.thread.providerId).toBe("codex");
    } finally {
      sqlite.close();
    }
  });

  it("rewrites scheduler delivery prompts to use managed worktree paths", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async () => new Promise<void>(() => {}));
      providerRegistry.register(provider);

      const projectRoot = process.cwd();
      const worktreePath = "/tmp/jait-worktrees/jait-abcdef12";
      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
        gitService: {
          runStackedAction: async (): Promise<GitStepResult> => ({
            commit: { status: "skipped_no_changes" },
            push: { status: "skipped_not_requested" },
            branch: { status: "skipped_not_requested" },
            pr: { status: "skipped_not_requested" },
          }),
          isRepo: async () => true,
          getPreferredRemote: async () => "origin",
          getRemoteUrl: async () => "git@github.com:Widev-e-U/Jait.git",
          resolveDefaultBranch: async () => "main",
          createWorktree: async (_cwd: string, _baseBranch: string, newBranch: string) => ({
            path: worktreePath,
            branch: newBranch,
          }),
        },
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Cron task",
          kind: "delivery",
          workingDirectory: projectRoot,
          start: true,
          prompt: `<system>\nProject: ${projectRoot}\n</system>\n\nWork in ${projectRoot}\nRun the code quality rotation.`,
        },
        { ...context, requestedBy: "scheduler", projectRoot },
      );

      expect(result.ok).toBe(true);
      expect(provider.lastStartOptions?.workingDirectory).toBe(worktreePath);
      const sentPrompt = provider.sendTurn.mock.calls[0]?.[1] ?? "";
      expect(sentPrompt).toContain("Jait created this scheduled delivery thread in an isolated git worktree.");
      expect(sentPrompt).toContain(
        `Use this working directory for all file reads, edits, commands, tests, commits, and relative paths: ${worktreePath}`,
      );
      expect(sentPrompt).toContain(`Project: ${worktreePath}`);
      expect(sentPrompt).toContain(`Work in ${worktreePath}`);
      expect(sentPrompt).not.toContain(`Project: ${projectRoot}`);
      expect(sentPrompt).not.toContain(`Work in ${projectRoot}`);
      expect(sentPrompt.length).toBeGreaterThan(500);

      const data = result.data as { thread: { id: string } };
      const userActivity = threadService.getActivities(data.thread.id)
        .find((activity) => activity.kind === "message");
      expect(userActivity?.summary).toBe(sentPrompt.slice(0, 500));
      expect(userActivity?.payload).toEqual({ role: "user", content: sentPrompt });
    } finally {
      sqlite.close();
    }
  });

  it("can auto-stop a delivery thread after the first completed turn", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async () => {
        provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "One-shot delivery",
          kind: "delivery",
          start: true,
          prompt: "implement one focused fix",
          autoStopAfterTurn: true,
        },
        context,
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { id: string; status: string; providerSessionId: string | null } };
      expect(data.thread.status).toBe("completed");
      expect(data.thread.providerSessionId).toBeNull();
      expect(provider.stopSession).toHaveBeenCalledWith("mock-session-1");
      expect(threadService.getById(data.thread.id)?.status).toBe("completed");
    } finally {
      sqlite.close();
    }
  });

  it("auto-completes delegation threads after the first completed turn", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async () => {
        provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "One-shot helper",
          kind: "delegation",
          start: true,
          message: "Summarize the current state",
        },
        context,
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { id: string; status: string; providerSessionId: string | null } };
      expect(data.thread.status).toBe("completed");
      expect(data.thread.providerSessionId).toBeNull();
      expect(provider.stopSession).toHaveBeenCalledWith("mock-session-1");

      const stored = threadService.getById(data.thread.id);
      expect(stored?.status).toBe("completed");
      expect(stored?.providerSessionId).toBeNull();
      expect(stored?.completedAt).toBeTruthy();
    } finally {
      sqlite.close();
    }
  });

  it("marks delivery threads completed after the first turn while keeping them resumable", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockImplementation(async () => {
        provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          model: "gpt-5-codex",
          title: "Delivery thread",
          kind: "delivery",
          start: true,
          message: "Implement the fix",
        },
        context,
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { id: string; status: string; providerSessionId: string | null } };
      expect(data.thread.status).toBe("completed");
      expect(data.thread.providerSessionId).toBe("mock-session-1");
      expect(provider.stopSession).not.toHaveBeenCalled();

      const stored = threadService.getById(data.thread.id);
      expect(stored?.status).toBe("completed");
      expect(stored?.providerSessionId).toBe("mock-session-1");
      expect(stored?.completedAt).toBeTruthy();
    } finally {
      sqlite.close();
    }
  });

  it("loads the requested built-in for each worker turn without persisting its instructions", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);
      const skillRegistry = new SkillRegistry();
      await skillRegistry.discover([{ path: fileURLToPath(new URL("../../skills", import.meta.url)), source: "bundled" }]);
      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId, title: "Check records", providerId: "codex", model: "gpt-5-codex",
      });
      const tool = createThreadControlTool({ threadService, providerRegistry, userService, sessionState, skillRegistry });
      const start = "Show my meeting notes";
      const followUp = "/messenger find the latest message";
      expect(await tool.execute({ action: "start", threadId: thread.id, prompt: start }, context)).toMatchObject({ ok: true });
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", expect.stringContaining("meeting.notes.read"), undefined);
      provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });

      expect(await tool.execute({ action: "send", threadId: thread.id, prompt: followUp }, context)).toMatchObject({ ok: true });
      expect(provider.sendTurn).toHaveBeenLastCalledWith("mock-session-1", expect.stringContaining("messenger.rooms"), undefined);
      expect(provider.sendTurn).toHaveBeenLastCalledWith("mock-session-1", expect.not.stringContaining("meeting.notes.read"), undefined);
      const messages = threadService.getActivities(thread.id).filter(activity => activity.kind === "message");
      expect(messages).toHaveLength(2);
      for (const prompt of [start, followUp]) {
        expect(messages).toContainEqual(expect.objectContaining({
          summary: prompt, payload: expect.objectContaining({ role: "user", content: prompt }),
        }));
      }
    } finally { sqlite.close(); }
  });

  it("reuses a completed thread session for follow-up sends and clears completedAt", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId,
        title: "Delivery thread",
        providerId: "codex",
      });
      threadService.update(thread.id, {
        status: "completed",
        providerSessionId: "mock-session-1",
        completedAt: "2026-04-21T00:00:00.000Z",
      });

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "send",
          threadId: thread.id,
          message: "Continue with the fix",
        },
        context,
      );

      expect(result.ok).toBe(true);
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", "Continue with the fix", undefined);
      expect(threadService.getById(thread.id)).toMatchObject({
        status: "running",
        completedAt: null,
      });
    } finally {
      sqlite.close();
    }
  });

  it("send restarts a thread whose provider session is gone instead of stranding it running", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "jait");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("jait");
      provider.hasSession.mockReturnValue(false);
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId,
        title: "Blocked delivery thread",
        providerId: "jait",
      });
      threadService.addActivity(thread.id, "message", "Investigate the bug", {
        role: "user",
        content: "Investigate the bug",
      });
      threadService.update(thread.id, {
        status: "blocked",
        providerSessionId: "dead-session",
        model: "mock-model",
        error: "Execution blocked: fixture",
      });

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "send",
          threadId: thread.id,
          message: "Run again after the fix",
        },
        context,
      );

      expect(result.ok).toBe(true);
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", expect.stringContaining("Run again after the fix"), undefined);
      expect(threadService.getById(thread.id)).toMatchObject({
        status: "running",
        providerSessionId: "mock-session-1",
      });
    } finally {
      sqlite.close();
    }
  });

  it("send with a new provider continues the same persona thread on a fresh session", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const codex = new MockThreadProvider("codex");
      const claude = new MockThreadProvider("claude-code");
      providerRegistry.register(codex);
      providerRegistry.register(claude);

      const threadService = new ThreadService(db);
      threadService.savePersonaAgent(context.userId, { id: "agent-1", name: "Builder", providerId: "codex", model: null });
      const thread = threadService.create({
        userId: context.userId,
        personaAgentId: "agent-1",
        title: "Fix parser",
        providerId: "codex",
        model: "old-model",
        workingDirectory: process.cwd(),
      });
      threadService.addActivity(thread.id, "message", "Fix parser", { role: "user", content: "Fix parser without changing the public API." });
      threadService.update(thread.id, {
        status: "error",
        providerSessionId: "dead-codex-session",
        error: "Usage limit reached",
      });

      const tool = createThreadControlTool({ threadService, providerRegistry, userService, sessionState });
      const result = await tool.execute(
        {
          action: "send",
          threadId: thread.id,
          message: "Continue please",
          providerId: "claude-code",
          model: "new-model",
        },
        { ...context, runtimeMode: "full-access" },
      );

      expect(result.ok).toBe(true);
      expect(codex.stopSession).toHaveBeenCalledWith("dead-codex-session");
      expect(claude.sendTurn).toHaveBeenCalledWith(
        "mock-session-1",
        expect.stringContaining("Continue please"),
        undefined,
      );
      expect(threadService.getById(thread.id)).toMatchObject({
        providerId: "claude-code",
        model: "new-model",
        personaAgentId: "agent-1",
        status: "running",
        providerSessionId: "mock-session-1",
      });
    } finally {
      sqlite.close();
    }
  });

  it("send with a new provider refuses while the thread is running without mutating it", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const codex = new MockThreadProvider("codex");
      const claude = new MockThreadProvider("claude-code");
      providerRegistry.register(codex);
      providerRegistry.register(claude);

      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId,
        title: "Running thread",
        providerId: "codex",
        model: "old-model",
      });
      threadService.update(thread.id, { status: "running", providerSessionId: "mock-session-1" });

      const tool = createThreadControlTool({ threadService, providerRegistry, userService, sessionState });
      const result = await tool.execute(
        {
          action: "send",
          threadId: thread.id,
          message: "Continue please",
          providerId: "claude-code",
          model: "new-model",
        },
        context,
      );

      expect(result.ok).toBe(false);
      expect(result.message).toContain("Stop the thread");
      expect(claude.sendTurn).not.toHaveBeenCalled();
      expect(codex.stopSession).not.toHaveBeenCalled();
      expect(threadService.getById(thread.id)).toMatchObject({
        providerId: "codex",
        model: "old-model",
        status: "running",
        providerSessionId: "mock-session-1",
      });
    } finally {
      sqlite.close();
    }
  });

  it("send marks the thread errored instead of leaving it running when the turn dispatch fails", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.sendTurn.mockRejectedValueOnce(new Error("Unknown session: mock-session-1"));
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId,
        title: "Delivery thread",
        providerId: "codex",
      });
      threadService.update(thread.id, {
        status: "completed",
        providerSessionId: "mock-session-1",
        completedAt: "2026-04-21T00:00:00.000Z",
      });

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "send",
          threadId: thread.id,
          message: "Continue with the fix",
        },
        context,
      );

      expect(result.ok).toBe(false);
      expect(result.message).toContain("Unknown session");
      expect(threadService.getById(thread.id)?.status).toBe("error");
    } finally {
      sqlite.close();
    }
  });

  it("replays prior thread history when starting a fresh session for an existing thread", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId,
        title: "Delivery thread",
        providerId: "codex",
      });
      threadService.addActivity(thread.id, "message", "Investigate the bug", {
        role: "user",
        content: "Investigate the bug",
        fullContent: "Investigate the bug",
      });
      threadService.addActivity(thread.id, "message", "The issue is stale completion state.", {
        role: "assistant",
        content: "The issue is stale completion state.",
      });
      threadService.update(thread.id, {
        status: "completed",
        providerSessionId: null,
        completedAt: "2026-04-21T00:00:00.000Z",
      });

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "start",
          model: "gpt-5-codex",
          threadId: thread.id,
          message: "Apply the fix",
        },
        context,
      );

      expect(result.ok).toBe(true);
      const sentMessage = provider.sendTurn.mock.calls[0]?.[1];
      expect(sentMessage).toEqual(expect.stringContaining("<thread-history>"));
      expect(sentMessage).toEqual(expect.stringContaining("User: Investigate the bug"));
      expect(sentMessage).toEqual(expect.stringContaining("Assistant: The issue is stale completion state."));
      expect(sentMessage).toEqual(expect.stringContaining("Apply the fix"));
    } finally {
      sqlite.close();
    }
  });

  it("refuses to create a thread when the caller does not pass a provider", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      // User settings, session cliModels and the caller context all say codex.
      // None of that may be inherited: the user has to name the provider.
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex", {
        model: "gpt-5-codex",
      });
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          title: "Use selected provider",
          start: true,
          message: "inspect ui",
        },
        { ...context, providerId: "codex", model: "gpt-5-codex" },
      );

      expect(result.ok).toBe(false);
      expect((result as { message: string }).message).toBe(
        "No provider was supplied for this thread. Autonomous work never picks a provider: ask the user which provider and model to use, then pass them explicitly.",
      );
      expect(result.data).toBeUndefined();
      expect(provider.lastStartOptions).toBeNull();
    } finally {
      sqlite.close();
    }
  });

  it("runs a stored provider thread with the model stored on it, not the calling chat's", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex", {
        model: "gpt-5-codex",
      });
      const providerRegistry = new ProviderRegistry();
      const jaitProvider = new MockThreadProvider("jait");
      providerRegistry.register(new MockThreadProvider("codex"));
      providerRegistry.register(jaitProvider);

      const threadService = new ThreadService(db);
      // The thread was created by a user who explicitly chose jait + this model.
      const thread = threadService.create({
        userId: context.userId,
        title: "Jait worker driven from Codex",
        providerId: "jait",
        model: "deepseek-v4.1-flash:cloud",
      });

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "start",
          threadId: thread.id,
          message: "Run the delegated worker",
        },
        { ...context, providerId: "codex", model: "gpt-5-codex" },
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { providerId: string; model: string | null } };
      expect(data.thread.providerId).toBe("jait");
      expect(data.thread.model).toBe("deepseek-v4.1-flash:cloud");
      expect(jaitProvider.sendTurn).toHaveBeenCalledTimes(1);
      // The caller's codex model must not leak into the jait thread.
      expect(jaitProvider.lastStartOptions?.model).toBe("deepseek-v4.1-flash:cloud");
    } finally {
      sqlite.close();
    }
  });

  it("refuses to start a thread with no stored model until the caller passes one", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      // The jait chat, its user settings and its session state all carry a model.
      // None of it may be used for the codex thread: the loop never picks a model.
      const { userService, sessionState, context } = createSelectedProviderContext(db, "jait", {
        model: "jait-default",
      });
      const providerRegistry = new ProviderRegistry();
      const codexProvider = new MockThreadProvider("codex");
      providerRegistry.register(new MockThreadProvider("jait"));
      providerRegistry.register(codexProvider);

      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId,
        title: "Codex worker driven from Jait",
        providerId: "codex",
      });

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const refused = await tool.execute(
        {
          action: "start",
          threadId: thread.id,
          message: "Run the delegated worker",
        },
        { ...context, providerId: "jait", model: "jait-default" },
      );

      expect(refused.ok).toBe(false);
      expect((refused as { message: string }).message).toMatch(/model/i);
      expect(codexProvider.lastStartOptions).toBeNull();
      expect(threadService.getById(thread.id)?.model).toBeNull();

      // The explicit model the caller passes is persisted before the thread starts.
      const started = await tool.execute(
        {
          action: "start",
          threadId: thread.id,
          model: "gpt-5-codex",
          message: "Run the delegated worker",
        },
        { ...context, providerId: "jait", model: "jait-default" },
      );

      expect(started.ok).toBe(true);
      const data = started.data as { thread: { providerId: string; model: string | null } };
      expect(data.thread.providerId).toBe("codex");
      expect(data.thread.model).toBe("gpt-5-codex");
      expect(threadService.getById(thread.id)?.model).toBe("gpt-5-codex");
      expect(codexProvider.sendTurn).toHaveBeenCalledTimes(1);
      // The jait chat's model never reaches the codex thread.
      expect(codexProvider.lastStartOptions?.model).toBe("gpt-5-codex");
    } finally {
      sqlite.close();
    }
  });

  it("does not inherit the caller model even when provider matches the thread", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      // The calling chat runs codex with gpt-5-codex. The thread stores
      // gpt-5-mini because that is what the user explicitly picked for it.
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex", {
        model: "gpt-5-codex",
      });
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: context.userId,
        title: "Same-provider thread",
        providerId: "codex",
        model: "gpt-5-mini",
      });

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "start",
          threadId: thread.id,
          message: "Continue here",
        },
        { ...context, providerId: "codex", model: "gpt-5-codex" },
      );

      expect(result.ok).toBe(true);
      // The caller's "gpt-5-codex" must not leak in: only the model explicitly
      // chosen for the thread may run it.
      expect(provider.lastStartOptions?.model).toBe("gpt-5-mini");
    } finally {
      sqlite.close();
    }
  });

  it("refuses to create a thread from session state alone", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      // User settings and session cliModels both select codex + gpt-5-codex.
      // Neither may be used to create or start a thread.
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex", {
        model: "gpt-5-codex",
      });
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const noProvider = await tool.execute(
        {
          action: "create",
          title: "Use selected model",
          start: true,
          message: "inspect ui",
        },
        context,
      );

      expect(noProvider.ok).toBe(false);
      expect((noProvider as { message: string }).message).toBe(
        "No provider was supplied for this thread. Autonomous work never picks a provider: ask the user which provider and model to use, then pass them explicitly.",
      );

      const noModel = await tool.execute(
        {
          action: "create",
          title: "Use selected model",
          providerId: "codex",
          start: true,
          message: "inspect ui",
        },
        context,
      );

      expect(noModel.ok).toBe(false);
      expect((noModel as { message: string }).message).toMatch(/model/i);
      expect(provider.lastStartOptions).toBeNull();
    } finally {
      sqlite.close();
    }
  });

  it("stores the explicitly requested provider and model even when user settings differ", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      // User settings and session state both point at codex + gpt-5-codex.
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex", {
        model: "gpt-5-codex",
      });
      const providerRegistry = new ProviderRegistry();
      const jaitProvider = new MockThreadProvider("jait");
      providerRegistry.register(new MockThreadProvider("codex"));
      providerRegistry.register(jaitProvider);

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          title: "Use selected jait provider",
          providerId: "jait",
          model: "deepseek-v4.1-flash:cloud",
          start: true,
          message: "inspect ui",
        },
        context,
      );

      expect(result.ok).toBe(true);
      const data = result.data as {
        thread: { providerId: string; model: string | null; providerSessionId: string | null };
      };
      expect(data.thread.providerId).toBe("jait");
      expect(data.thread.model).toBe("deepseek-v4.1-flash:cloud");
      expect(data.thread.providerSessionId).toBe("mock-session-1");
      expect(jaitProvider.lastStartOptions?.model).toBe("deepseek-v4.1-flash:cloud");
    } finally {
      sqlite.close();
    }
  });

  it("creates a thread without a model when it does not start a turn, storing it as unset", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      // gpt-4.1 sits in user settings and session state; it must not be stored.
      const { userService, sessionState, context } = createSelectedProviderContext(db, "jait", {
        model: "gpt-4.1",
      });
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("jait");
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create",
          title: "Use selected jait model",
          providerId: "jait",
          start: false,
          message: "inspect ui",
        },
        context,
      );

      expect(result.ok).toBe(true);
      const data = result.data as { thread: { providerId: string; model: string | null } };
      expect(data.thread.providerId).toBe("jait");
      // The model selected in user settings/session state is ignored.
      expect(data.thread.model).toBeNull();
      expect(provider.lastStartOptions).toBeNull();
      expect(
        threadService.getById((result.data as { thread: { id: string } }).thread.id)?.model,
      ).toBeNull();
    } finally {
      sqlite.close();
    }
  });

  it("requires the calling agent to name a supported thread provider", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
      });

      const result = await tool.execute(
        {
          action: "create",
          title: "Missing provider",
          prompt: "inspect ui",
        },
        makeContext(),
      );

      expect(result.ok).toBe(false);
      expect(result.message).toBe(
        "No provider was supplied for this thread. Autonomous work never picks a provider: ask the user which provider and model to use, then pass them explicitly.",
      );
      expect(result.data).toBeUndefined();
    } finally {
      sqlite.close();
    }
  });

  it("does not take the provider or model from the live tool context", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));
      providerRegistry.register(new MockThreadProvider("jait"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
      });

      const result = await tool.execute(
        {
          action: "create",
          title: "Use live codex context",
          providerId: "jait",
          model: "deepseek-v4.1-flash:cloud",
          prompt: "inspect ui",
        },
        makeContext("user-1", {
          providerId: "codex",
          model: "gpt-5-codex",
          runtimeMode: "supervised",
        }),
      );

      expect(result.ok).toBe(true);
      const data = result.data as {
        thread: { providerId: string; model: string | null };
      };
      // The live caller context said codex / gpt-5-codex; it is ignored.
      expect(data.thread.providerId).toBe("jait");
      expect(data.thread.model).toBe("deepseek-v4.1-flash:cloud");
      // Runtime mode is still resolved from context (unchanged behavior).
      expect(data.thread).not.toHaveProperty("runtimeMode");
    } finally {
      sqlite.close();
    }
  });

  it("ignores the provider and model selected in user/session state", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const userService = new UserService(db);
      const user = userService.createUser("thread-owner", "password");
      userService.updateSettings(user.id, { chatProvider: "codex" });

      const sessionState = new SessionStateService(db);
      sessionState.set("s-thread-tools", {
        "chat.providerRuntimeMode": "supervised",
        "chat.cliModels": { codex: "gpt-5-codex" },
      });

      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));
      providerRegistry.register(new MockThreadProvider("jait"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      // Nothing explicitly chosen: user settings and session state alone are
      // not a user decision, so the call is refused.
      const refused = await tool.execute(
        {
          action: "create",
          title: "Use selected chat defaults",
          prompt: "inspect ui",
        },
        makeContext(user.id),
      );

      expect(refused.ok).toBe(false);
      expect((refused as { message: string }).message).toMatch(/provider/i);

      const result = await tool.execute(
        {
          action: "create",
          title: "Use selected chat defaults",
          providerId: "jait",
          model: "deepseek-v4.1-flash:cloud",
          prompt: "inspect ui",
        },
        makeContext(user.id),
      );

      expect(result.ok).toBe(true);
      const data = result.data as {
        thread: { providerId: string; model: string | null };
      };
      // User settings said codex and the session said codex/gpt-5-codex: ignored.
      expect(data.thread.providerId).toBe("jait");
      expect(data.thread.model).toBe("deepseek-v4.1-flash:cloud");
      // Runtime mode still comes from session state (unchanged behavior).
      expect(data.thread).not.toHaveProperty("runtimeMode");
    } finally {
      sqlite.close();
    }
  });

  it("requires an explicit model when starting a thread that has none stored", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: "user-1",
        title: "Restart with selected provider",
        providerId: "codex",
      });

      const providerRegistry = new ProviderRegistry();
      const codexProvider = new MockThreadProvider("codex");
      providerRegistry.register(codexProvider);
      providerRegistry.register(new MockThreadProvider("jait"));

      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
      });

      const refused = await tool.execute(
        {
          action: "start",
          threadId: thread.id,
          message: "inspect ui",
        },
        makeContext("user-1"),
      );

      expect(refused.ok).toBe(false);
      expect((refused as { message: string }).message).toMatch(/model/i);
      expect(codexProvider.lastStartOptions).toBeNull();

      const result = await tool.execute(
        {
          action: "start",
          threadId: thread.id,
          model: "gpt-5-codex",
          message: "inspect ui",
        },
        makeContext("user-1"),
      );

      expect(result.ok).toBe(true);
      const data = result.data as {
        thread: { providerId: string; model: string | null; providerSessionId: string | null };
      };
      // The stored provider is kept; only the model had to be supplied.
      expect(data.thread.providerId).toBe("codex");
      expect(data.thread.model).toBe("gpt-5-codex");
      expect(data.thread.providerSessionId).toBe("mock-session-1");
    } finally {
      sqlite.close();
    }
  });

  it("creates multiple threads in one call", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));
      providerRegistry.register(new MockThreadProvider("claude-code"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
        gitService: {
          runStackedAction: async (): Promise<GitStepResult> => ({
            commit: { status: "skipped_no_changes" },
            push: { status: "skipped_not_requested" },
            branch: { status: "skipped_not_requested" },
            pr: { status: "skipped_not_requested" },
          }),
        },
      });

      const result = await tool.execute(
        {
          action: "create_many",
          providerId: "codex",
          model: "gpt-5-codex",
          prompt: "inspect ui",
          threads: [
            { title: "Thread A" },
            { title: "Thread B" },
          ],
        },
        context,
      );

      expect(result.ok).toBe(true);
      const data = result.data as { threads: Array<{ title: string; providerId: string }> };
      expect(data.threads).toHaveLength(2);
      expect(data.threads.map((t) => t.title)).toContain("Thread A");
      expect(data.threads.map((t) => t.title)).toContain("Thread B");
      expect(data.threads.every((thread) => thread.providerId === "codex")).toBe(true);
    } finally {
      sqlite.close();
    }
  });

  it("waits for create_many started threads to finish before returning", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      let sessionCount = 0;
      provider.startSession = async (options: StartSessionOptions): Promise<ProviderSession> => {
        provider.lastStartOptions = options;
        sessionCount += 1;
        const sessionId = `mock-session-${sessionCount}`;
        provider.emit({ type: "session.started", sessionId });
        return {
          id: sessionId,
          providerId: provider.id,
          threadId: options.threadId,
          status: "running",
          runtimeMode: options.mode,
          startedAt: new Date().toISOString(),
        };
      };
      provider.sendTurn.mockImplementation(async (sessionId: string) => {
        setTimeout(() => {
          provider.emit({
            type: "message",
            sessionId,
            role: "assistant",
            content: `Specialist ${sessionId} finished with findings.`,
          });
          provider.emit({ type: "turn.completed", sessionId });
        }, 25);
      });
      providerRegistry.register(provider);

      const threadService = new ThreadService(db);
      const outputChunks: string[] = [];
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
      });

      const result = await tool.execute(
        {
          action: "create_many",
          providerId: "codex",
          model: "gpt-5-codex",
          prompt: "inspect ui",
          start: true,
          threads: [
            { title: "Thread A" },
            { title: "Thread B" },
          ],
        },
        { ...context, onOutputChunk: (chunk) => outputChunks.push(chunk) },
      );

      expect(result.ok).toBe(true);
      expect(result.message).toContain("Created 2 thread(s) and waited for 2 to finish.");
      expect(result.message).toContain("• Thread A [delegation · completed]");
      expect(result.message).toContain("• Thread B [delegation · completed]");
      expect(outputChunks.join("")).toContain("Waiting for 2 thread(s) to finish");
      const data = result.data as {
        threads: Array<{ status: string; completedAt: string | null }>;
        threadSummaries: Array<{ finalMessage: string | null; assistantMessages: string[] }>;
      };
      expect(data.threads).toHaveLength(2);
      expect(data.threads.every((thread) => thread.status === "completed")).toBe(true);
      expect(data.threads.every((thread) => Boolean(thread.completedAt))).toBe(true);
      expect(data.threadSummaries).toHaveLength(2);
      expect(data.threadSummaries.map((summary) => summary.finalMessage)).toEqual(expect.arrayContaining([
        "Specialist mock-session-1 finished with findings.",
        "Specialist mock-session-2 finished with findings.",
      ]));
      expect(data.threadSummaries.every((summary) => summary.assistantMessages.length === 1)).toBe(true);
    } finally {
      sqlite.close();
    }
  });

  it("routes Auto thread tasks independently and respects pinned choices", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      sessionState.set(context.sessionId, { "chat.provider": "auto" });
      userService.updateSettings(context.userId, { apiKeys: { JEV_API_KEY: "thread-routing" } });
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      provider.listModels.mockResolvedValue([{ id: "small", name: "Small" }, { id: "large", name: "Large" }]);
      providerRegistry.register(provider);
      const providerUsageService = new ProviderUsageService(db);
      providerUsageService.recordClaudeRateLimit(provider.id, "claude-code", {
        status: "allowed_warning", utilization: 0.94, rateLimitType: "five_hour", resetsAt: Math.floor(Date.now() / 1000) + 60,
      });
      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({ threadService, providerRegistry, userService,
        sessionState, providerUsageService, config: {} as import("../config.js").AppConfig });
      const fetcher = vi.fn(async (_url, init) => Response.json({ model: "router", answers: {
        route: { type: "choice", choice: JSON.parse(init.body).state === "review" ? "m1" : "m0" },
      } }));
      vi.stubGlobal("fetch", fetcher);
      const result = await tool.execute({ action: "create_many", threads: [
        { title: "A", prompt: "review" }, { title: "B", prompt: "format" },
        { title: "C", prompt: "format", providerId: "codex", model: "pinned" },
      ] }, context);
      expect(result.ok).toBe(true);
      expect(fetcher).toHaveBeenCalledTimes(2);
      for (const [, init] of fetcher.mock.calls) {
        const criteria = JSON.parse(init.body).questions.route.criteria;
        expect(JSON.parse(criteria.m0)).toMatchObject({ usage: { usedPercent: 94, nearLimit: true } });
      }
      expect(Object.fromEntries(threadService.list(context.userId).map(t => [t.title, t.model])))
        .toEqual({ A: "large", B: "small", C: "pinned" });
    } finally { vi.unstubAllGlobals(); sqlite.close(); }
  });

  it("refuses create_many when the caller passes no provider or no model", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      // The selected provider/model live in user settings and session state,
      // but a bulk create still needs an explicit choice from the caller.
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex", {
        model: "gpt-5-codex",
      });
      const providerRegistry = new ProviderRegistry();
      const codexProvider = new MockThreadProvider("codex");
      providerRegistry.register(codexProvider);
      providerRegistry.register(new MockThreadProvider("claude-code"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
        userService,
        sessionState,
      });

      const noProvider = await tool.execute(
        {
          action: "create_many",
          prompt: "inspect ui",
          threads: [{ title: "Thread A" }, { title: "Thread B" }],
        },
        context,
      );

      expect(noProvider.ok).toBe(false);
      expect((noProvider as { message: string }).message).toMatch(/provider/i);
      expect(noProvider.data).toBeUndefined();

      const noModel = await tool.execute(
        {
          action: "create_many",
          providerId: "codex",
          prompt: "inspect ui",
          threads: [{ title: "Thread A" }, { title: "Thread B" }],
        },
        context,
      );

      expect(noModel.ok).toBe(false);
      expect((noModel as { message: string }).message).toMatch(/model/i);
      expect(noModel.data).toBeUndefined();
      // Nothing was created, so nothing could start a turn.
      expect(codexProvider.lastStartOptions).toBeNull();
    } finally {
      sqlite.close();
    }
  });

  it("uses only the explicitly passed provider and model for create_many, not the live caller context", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
      });

      const result = await tool.execute(
        {
          action: "create_many",
          providerId: "codex",
          model: "gpt-5-mini",
          prompt: "inspect ui",
          threads: [{ title: "Thread A" }, { title: "Thread B" }],
        },
        makeContext("user-1", {
          providerId: "codex",
          model: "gpt-5-codex",
          runtimeMode: "supervised",
        }),
      );

      expect(result.ok).toBe(true);
      const data = result.data as {
        threads: Array<{ providerId: string; model: string | null }>;
      };
      expect(data.threads).toHaveLength(2);
      expect(data.threads.every((thread) => thread.providerId === "codex")).toBe(true);
      // The caller context said "gpt-5-codex"; the explicit "gpt-5-mini" wins.
      expect(data.threads.every((thread) => thread.model === "gpt-5-mini")).toBe(true);
      // Runtime mode still follows the caller context (unchanged behavior).
      expect(data.threads.every((thread) => !("runtimeMode" in thread))).toBe(true);
    } finally {
      sqlite.close();
    }
  });

  it("applies the active project directory to explicitly configured create_many threads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));

      const tool = createThreadControlTool({
        threadService: new ThreadService(db),
        providerRegistry,
      });

      const projectRoot = process.cwd();
      const result = await tool.execute(
        {
          action: "create_many",
          providerId: "codex",
          model: "gpt-5-codex",
          prompt: "inspect ui",
          threads: [
            { title: "Thread A" },
            { title: "Thread B" },
          ],
        },
        makeContext("user-1", {
          providerId: "codex",
        }),
      );

      expect(result.ok).toBe(true);
      const data = result.data as { threads: Array<{ workingDirectory: string | null }> };
      expect(data.threads).toHaveLength(2);
      expect(data.threads.every((thread) => thread.workingDirectory === projectRoot)).toBe(true);
    } finally {
      sqlite.close();
    }
  });

  it("creates a PR and returns a direct link while updating thread metadata", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: "user-1",
        title: "Implement feature",
        providerId: "codex",
        workingDirectory: process.cwd(),
      });
      threadService.markCompleted(thread.id);

      const prUrl = "https://github.com/acme/repo/pull/42";
      const tool = createThreadControlTool({
        threadService,
        providerRegistry: new ProviderRegistry(),
        gitService: {
          runStackedAction: async (): Promise<GitStepResult> => ({
            commit: { status: "created", commitSha: "abc123", subject: "feat: implement feature" },
            push: { status: "pushed", branch: "feature/awesome" },
            branch: { status: "skipped_not_requested" },
            pr: {
              status: "created",
              url: prUrl,
              number: 42,
              baseBranch: "main",
              headBranch: "feature/awesome",
              title: "feat: implement feature",
            },
          }),
        },
      });

      const result = await tool.execute(
        {
          action: "create_pr",
          threadId: thread.id,
          commitMessage: "feat: implement feature",
          baseBranch: "main",
        },
        makeContext(),
      );

      expect(result.ok).toBe(true);
      expect(result.message).toContain(prUrl);
      const data = result.data as { prUrl: string | null };
      expect(data.prUrl).toBe(prUrl);

      const updated = threadService.getById(thread.id);
      expect(updated?.prUrl).toBe(prUrl);
      expect(updated?.prNumber).toBe(42);
      expect(updated?.prTitle).toBe("feat: implement feature");
      expect(updated?.prState).toBe("open");
    } finally {
      sqlite.close();
    }
  });

  it.each(["commit", "commit_push", "commit_push_pr"] as const)("allows a running delivery to publish its own work: %s", async (gitAction) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      const thread = threadService.create({ userId: "user-1", title: "Deliver fix", providerId: "jait", workingDirectory: process.cwd() });
      threadService.markRunning(thread.id, "provider-session");
      const runStackedAction = vi.fn(async (): Promise<GitStepResult> => ({
        commit: { status: "created", commitSha: "abc123", subject: "fix: deliver" },
        push: { status: "pushed", branch: "fix/deliver" },
        branch: { status: "skipped_not_requested" },
        pr: { status: "skipped_not_requested" },
      }));
      const tool = createThreadControlTool({ threadService, providerRegistry: new ProviderRegistry(), gitService: { runStackedAction } });
      const result = await tool.execute({ action: "create_pr", threadId: thread.id, gitAction }, { ...makeContext(), threadId: thread.id, sessionId: thread.id });
      expect(result.ok).toBe(true);
      expect(runStackedAction).toHaveBeenCalledTimes(1);
      expect(threadService.getById(thread.id)?.status).toBe("running");
      expect(threadService.getById(thread.id)?.completedAt).toBeNull();
    } finally { sqlite.close(); }
  });

  it.each([true, false])("uses the saved agent App for publication and refuses personal fallback: connected=%s", async connected => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      const thread = threadService.create({ userId: "user-1", personaAgentId: "agent-1", title: "Deliver fix", providerId: "jait", workingDirectory: process.cwd() });
      threadService.markRunning(thread.id, "provider-session");
      const runStackedAction = vi.fn(async (): Promise<GitStepResult> => ({
        commit: { status: "created", commitSha: "abc123", subject: "fix: deliver" },
        push: { status: "pushed", branch: "fix/deliver" },
        branch: { status: "skipped_not_requested" }, pr: { status: "skipped_not_requested" },
      }));
      const mintInstallationToken = vi.fn(async () => ({ token: "fixture-app-token", expiresAt: "", permissions: null, repositorySelection: null }));
      const tool = createThreadControlTool({
        threadService, providerRegistry: new ProviderRegistry(), gitService: { runStackedAction },
        ...(connected ? { agentGithubAppService: { mintInstallationToken } } : {}),
      });
      const result = await tool.execute({ action: "create_pr", threadId: thread.id, gitAction: "commit_push" }, { ...makeContext(), threadId: thread.id, sessionId: thread.id });
      expect(result.ok).toBe(connected);
      if (connected) {
        expect(mintInstallationToken).toHaveBeenCalledWith("user-1", "agent-1");
        expect(runStackedAction).toHaveBeenCalledWith(process.cwd(), "commit_push", undefined, false, undefined, "fixture-app-token");
        expect(JSON.stringify(result)).not.toContain("fixture-app-token");
      } else expect(runStackedAction).not.toHaveBeenCalled();
    } finally { sqlite.close(); }
  });

  it("rejects PR creation until the thread is completed", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      const thread = threadService.create({
        userId: "user-1",
        title: "Implement feature",
        providerId: "codex",
        workingDirectory: process.cwd(),
      });

      const runStackedAction = vi.fn(async (): Promise<GitStepResult> => ({
        commit: { status: "created", commitSha: "abc123", subject: "feat: implement feature" },
        push: { status: "pushed", branch: "feature/awesome" },
        branch: { status: "skipped_not_requested" },
        pr: {
          status: "created",
          url: "https://github.com/acme/repo/pull/42",
          number: 42,
          baseBranch: "main",
          headBranch: "feature/awesome",
          title: "feat: implement feature",
        },
      }));

      const tool = createThreadControlTool({
        threadService,
        providerRegistry: new ProviderRegistry(),
        gitService: {
          runStackedAction,
        },
      });

      const result = await tool.execute(
        {
          action: "create_pr",
          threadId: thread.id,
          commitMessage: "feat: implement feature",
          baseBranch: "main",
        },
        makeContext(),
      );

      expect(result.ok).toBe(false);
      expect(result.message).toBe("Thread must be completed before creating a pull request.");
      expect(runStackedAction).not.toHaveBeenCalled();
    } finally {
      sqlite.close();
    }
  });

  it("resolves a managed worktree path back to the main repo root before creating a sibling delivery worktree", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const { mkdtempSync, rmSync } = await import("node:fs");
    const { tmpdir } = await import("node:os");
    const { join } = await import("node:path");
    const parentWorktree = mkdtempSync(join(tmpdir(), "jait-parent-worktree-"));
    try {
      const { userService, sessionState, context } = createSelectedProviderContext(db, "codex");
      const providerRegistry = new ProviderRegistry();
      providerRegistry.register(new MockThreadProvider("codex"));
      const threadService = new ThreadService(db);
      const getMainRepoRoot = vi.fn(async () => "/repos/demo");
      const createWorktree = vi.fn(async (_cwd: string, _base: string, branch: string) => ({
        path: `/home/test/.jait/worktrees/demo/${branch.replace(/\//g, "-")}`,
        branch,
      }));
      const tool = createThreadControlTool({
        threadService,
        providerRegistry,
        userService,
        sessionState,
        gitService: {
          isRepo: vi.fn(async () => true),
          getMainRepoRoot,
          resolveDefaultBranch: vi.fn(async () => "main"),
          createWorktree,
          runStackedAction: vi.fn(),
        },
      });
      const result = await tool.execute(
        {
          action: "create",
          providerId: "codex",
          title: "Fix nested worktree branching",
          kind: "delivery",
          prompt: "Branch from main repo root instead of parent worktree",
          workingDirectory: parentWorktree,
          start: false,
        },
        context,
      );
      expect(result.ok).toBe(true);
      expect(getMainRepoRoot).toHaveBeenCalledWith(parentWorktree);
      expect(createWorktree).toHaveBeenCalledWith("/repos/demo", "main", expect.stringMatching(/^jait\//), undefined, { fastPath: true });
    } finally {
      rmSync(parentWorktree, { recursive: true, force: true });
      sqlite.close();
    }
  });

  it("filters a session's thread list by owner and summarizes the visible model", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threadService = new ThreadService(db);
      const tool = createThreadControlTool({ threadService, providerRegistry: new ProviderRegistry() });
      const context = makeContext();
      for (const userId of [context.userId, "other"]) {
        threadService.create({ userId, title: "Session work", sessionId: context.sessionId, providerId: "jait", model: `model-${userId}`, workingDirectory: process.cwd() });
      }
      const result = await tool.execute({ action: "list", sessionId: context.sessionId }, context);
      expect(result.message).toContain("model-user-1");
      expect(result.message).not.toContain("model-other");
      expect(result.data).toMatchObject({ threads: [{ userId: context.userId }] });
      const [own] = threadService.list(context.userId);
      threadService.addActivity(own!.id, "session", "Owner update");
      const activities = await tool.execute({ action: "activities", threadId: own!.id, limit: 1 }, context);
      expect(activities.message).toContain("Owner update");
      expect(await tool.execute({ action: "activities", threadId: own!.id }, makeContext("other")))
        .toMatchObject({ ok: false, message: "Thread not found." });
    } finally { sqlite.close(); }
  });

  it("is registered in the tool registry when thread deps are provided", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const tools = createToolRegistry(new SurfaceRegistry(), {
        threadService: new ThreadService(db),
        providerRegistry: new ProviderRegistry(),
      });
      expect(tools.listNames()).toContain("thread.control");
    } finally {
      sqlite.close();
    }
  });
});
