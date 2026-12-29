import Fastify from "fastify";
import { EventEmitter } from "node:events";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import type {
  CliProviderAdapter,
  ProviderEvent,
  ProviderInfo,
  ProviderSession,
  StartSessionOptions,
} from "../providers/contracts.js";
import { ProviderRegistry } from "../providers/registry.js";
import { signAuthToken } from "../security/http-auth.js";
import { AgentControlService } from "../services/agent-control.js";
import type { GitStepResult } from "../services/git.js";
import { SessionStateService } from "../services/session-state.js";
import { SkillRegistry } from "../skills/index.js";
import { ThreadService } from "../services/threads.js";
import { UserService } from "../services/users.js";
import { registerThreadRoutes, selectThreadSnapshotThreads } from "./threads.js";
import type { WsControlPlane } from "../ws.js";
import { interventionRunResumeRegistry } from "../services/intervention-run-resume.js";

async function authHeader(jwtSecret: string, userId: string) {
  const token = await signAuthToken({ id: userId, username: `${userId}-name` }, jwtSecret);
  return { authorization: `Bearer ${token}` };
}

async function waitFor(condition: () => boolean, timeoutMs = 2000) {
  const start = Date.now();
  while (!condition()) {
    if (Date.now() - start > timeoutMs) {
      throw new Error("Timed out waiting for condition");
    }
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

function expectThreadTurnMessage(message: unknown, startsWith: string): void {
  expect(message).toEqual(expect.stringContaining(startsWith));
}

class MockThreadProvider implements CliProviderAdapter {
  readonly id: "jait" | "codex" | "claude-code";
  readonly info: ProviderInfo;

  private emitter = new EventEmitter();
  readonly sendTurn = vi.fn(async (): Promise<void> => {
    return;
  });
  readonly hasSession = vi.fn((_sessionId: string): boolean => true);

  constructor(id: "jait" | "codex" | "claude-code" = "codex") {
    this.id = id;
    this.info = {
      id,
      name: id === "jait" ? "Mock Jait" : id === "claude-code" ? "Mock Claude Code" : "Mock Codex",
      description: "Test provider",
      available: true,
      modes: ["full-access", "supervised"],
    };
  }

  async checkAvailability(): Promise<boolean> {
    return true;
  }

  readonly startSessionCalls: StartSessionOptions[] = [];

  async startSession(options: StartSessionOptions): Promise<ProviderSession> {
    const sessionId = "mock-session-1";
    this.startSessionCalls.push(options);
    this.emit({ type: "session.started", sessionId });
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

  async stopSession(): Promise<void> {
    return;
  }

  onEvent(handler: (event: ProviderEvent) => void): () => void {
    this.emitter.on("event", handler);
    return () => this.emitter.off("event", handler);
  }

  emit(event: ProviderEvent): void {
    this.emitter.emit("event", event);
  }
}

describe("selectThreadSnapshotThreads", () => {
  const thread = (id: string) => ({ id });

  it("keeps a still-running thread ahead of the recency window", () => {
    // A long turn never advances its row updated_at, so the running thread is
    // older than every recent thread — it must still be in the snapshot.
    const recent = Array.from({ length: 11 }, (_, i) => thread(`recent-${i}`));
    const { threads, hasMore } = selectThreadSnapshotThreads([thread("running-old")], recent, 10);
    expect(threads.map((t) => t.id)).toEqual(["running-old", ...recent.slice(0, 9).map((t) => t.id)]);
    expect(hasMore).toBe(true);
  });

  it("includes every running thread even beyond the limit", () => {
    const running = Array.from({ length: 12 }, (_, i) => thread(`run-${i}`));
    const { threads, hasMore } = selectThreadSnapshotThreads(running, [thread("done-1")], 10);
    expect(threads.map((t) => t.id)).toEqual([...running.map((t) => t.id), "done-1"].slice(0, 12));
    expect(threads).toHaveLength(12);
    expect(hasMore).toBe(true);
  });

  it("does not duplicate a running thread that is also recent", () => {
    const { threads, hasMore } = selectThreadSnapshotThreads(
      [thread("a")],
      [thread("a"), thread("b")],
      10,
    );
    expect(threads.map((t) => t.id)).toEqual(["a", "b"]);
    expect(hasMore).toBe(false);
  });

  it("caps at the limit with hasMore when the recent fetch overflowed", () => {
    const recent = Array.from({ length: 11 }, (_, i) => thread(`r-${i}`));
    const { threads, hasMore } = selectThreadSnapshotThreads([], recent, 10);
    expect(threads).toHaveLength(10);
    expect(hasMore).toBe(true);
  });
});

describe("CLI execution safeguards", () => {
  it("requires an explicit thread approval decision and request identity", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const threadService = new ThreadService(db);
    const thread = threadService.create({ userId: "user-1", title: "Approval", providerId: "codex" });
    threadService.update(thread.id, { providerSessionId: "mock-session-1" });
    const provider = new MockThreadProvider();
    const respond = vi.spyOn(provider, "respondToApproval");
    const registry = new ProviderRegistry();
    registry.register(provider);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "approval-secret" };
    registerThreadRoutes(app, config, { threadService, providerRegistry: registry });
    const headers = await authHeader(config.jwtSecret, "user-1");
    for (const payload of [{}, { requestId: "req" }, { requestId: "req", approved: "yes" }, { requestId: "  ", approved: true }]) {
      const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/approve`, headers, payload });
      expect(response.statusCode).toBe(400);
    }
    expect(respond).not.toHaveBeenCalled();
    const denied = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/approve`, headers, payload: { requestId: "req", approved: false } });
    expect(denied.statusCode).toBe(200);
    expect(respond).toHaveBeenCalledWith("mock-session-1", "req", false);
    respond.mockRejectedValueOnce(new Error("stale"));
    const stale = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/approve`, headers, payload: { requestId: "stale", approved: true } });
    expect(stale.statusCode).toBe(409);
    expect(threadService.getActivities(thread.id).filter((activity) => activity.kind === "tool.approval-response")).toHaveLength(1);
    threadService.update(thread.id, { executionNodeId: "remote-node" });
    const remote = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/approve`, headers, payload: { requestId: "remote", approved: true } });
    expect(remote.statusCode).toBe(409);
    expect(respond).toHaveBeenCalledTimes(2);
    expect(threadService.getActivities(thread.id).filter((activity) => activity.kind === "tool.approval-response")).toHaveLength(1);
    await app.close();
    sqlite.close();
  });
  it("reopens a retired session on a follow-up and replays saved thread history", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const thread = service.create({ userId: "user-1", title: "Idle fixture", providerId: "codex", workingDirectory: process.cwd() });
    const provider = new MockThreadProvider();
    const registry = new ProviderRegistry(); registry.register(provider);
    const app = Fastify(); const config = loadConfig();
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry });
    try {
      const headers = await authHeader(config.jwtSecret, "user-1");
      const first = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/start`, headers,
        payload: { message: "Remember the parser accepts UTF-8", titleTask: "" } });
      expect(first.statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length === 1);
      const sessionId = service.getById(thread.id)!.providerSessionId!;
      provider.emit({ type: "turn.completed", sessionId });
      provider.emit({ type: "session.completed", sessionId });
      expect(service.getById(thread.id)?.providerSessionId).toBeNull();
      const followup = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/send`, headers,
        payload: { message: "Continue with the parser", titleTask: "" } });
      expect(followup.statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length === 2);
      expect(provider.startSessionCalls).toHaveLength(2);
      expect(provider.sendTurn.mock.calls[1]?.[1]).toContain("Remember the parser accepts UTF-8");
      expect(provider.sendTurn.mock.calls[1]?.[1]).toContain("Continue with the parser");
    } finally { await app.close(); sqlite.close(); }
  });

  it("reopens a blocked thread on a follow-up when its provider session died with the gateway", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const thread = service.create({ userId: "user-1", title: "Blocked fixture", providerId: "jait", workingDirectory: process.cwd(), model: "mock-model" });
    service.addActivity(thread.id, "message", "Remember the parser accepts UTF-8", { role: "user", content: "Remember the parser accepts UTF-8" });
    service.update(thread.id, { status: "blocked", providerSessionId: "dead-session", error: "Execution blocked: fixture" });
    const provider = new MockThreadProvider("jait");
    provider.hasSession.mockReturnValue(false);
    const registry = new ProviderRegistry(); registry.register(provider);
    const app = Fastify(); const config = { ...loadConfig(), nodeEnv: "test" as const };
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry });
    try {
      const headers = await authHeader(config.jwtSecret, "user-1");
      const followup = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/send`, headers,
        payload: { message: "Continue with the parser", titleTask: "" } });
      expect(followup.statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length === 1);
      expect(provider.startSessionCalls).toHaveLength(1);
      expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("Remember the parser accepts UTF-8");
      expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("Continue with the parser");
    } finally { await app.close(); sqlite.close(); }
  });

  it("reconciles a running thread whose provider session no longer exists", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const dead = service.create({ userId: "user-1", title: "Zombie", providerId: "jait", workingDirectory: process.cwd() });
    service.update(dead.id, { status: "running", providerSessionId: "dead-session" });
    const alive = service.create({ userId: "user-1", title: "Alive", providerId: "jait", workingDirectory: process.cwd() });
    service.update(alive.id, { status: "running", providerSessionId: "alive-session" });
    const provider = new MockThreadProvider("jait");
    provider.hasSession.mockImplementation((sessionId: string) => sessionId === "alive-session");
    const registry = new ProviderRegistry(); registry.register(provider);
    const app = Fastify(); const config = loadConfig();
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry });
    try {
      const reconcile = (app as unknown as { reconcileDeadThreadSessions?: () => number }).reconcileDeadThreadSessions;
      expect(typeof reconcile).toBe("function");
      expect(reconcile!()).toBe(1);
      expect(service.getById(dead.id)?.status).toBe("interrupted");
      expect(service.getById(dead.id)?.providerSessionId).toBeNull();
      expect(service.getById(alive.id)?.status).toBe("running");
    } finally { await app.close(); sqlite.close(); }
  });

  it.each(["quota", "environment"])("keeps %s failure terminal despite late provider completion", async failure => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const threadService = new ThreadService(db);
    const thread = threadService.create({ userId: "user-1", title: "Fixture", providerId: "codex", workingDirectory: process.cwd() });
    const provider = new MockThreadProvider(); const registry = new ProviderRegistry(); registry.register(provider);
    const interrupt = vi.spyOn(provider, "interruptTurn");
    const app = Fastify(); const config = loadConfig();
    registerThreadRoutes(app, config, { threadService, providerRegistry: registry });
    try {
      await app.ready();
      const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/start`,
        headers: await authHeader(config.jwtSecret, "user-1"), payload: { message: "Implement parser", titleTask: "" } });
      expect(response.statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length === 1);
      const sessionId = threadService.getById(thread.id)!.providerSessionId!;
      if (failure === "quota") provider.emit({ type: "session.error", sessionId, error: "Fixture quota exceeded" });
      else for (let i = 0; i < 3; i++) {
        const tool = ["execute", "terminal.run", "jait.terminal"][i]!;
        provider.emit({ type: "tool.start", sessionId, tool, args: { command: `attempt ${i}` }, callId: `call-${i}` });
        provider.emit({ type: "tool.result", sessionId, tool, ok: true, message: "Command exited",
          data: { exitCode: 128, output: "fatal: not a git repository" }, callId: `call-${i}` });
      }
      provider.emit({ type: "turn.completed", sessionId });
      provider.emit({ type: "session.completed", sessionId });
      expect(threadService.getById(thread.id)?.status).toBe(failure === "environment" ? "blocked" : "error");
      if (failure === "environment") {
        expect(interrupt).toHaveBeenCalledTimes(1);
        expect(threadService.getExecutionCheckpoint(thread.id)?.calls).toBe(3);
      }
    } finally { await app.close(); sqlite.close(); }
  });
});

describe("thread routes", () => {
  afterEach(() => {
    interventionRunResumeRegistry.clearForTests();
  });


  it("limits opt-in transcript summaries and deferred details to the owning thread", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: new ProviderRegistry() });
    try {
      const headers = await authHeader(config.jwtSecret, "owner");
      const otherHeaders = await authHeader(config.jwtSecret, "foreign");
      const thread = service.create({ userId: "owner", title: "History", providerId: "codex" });
      const other = service.create({ userId: "owner", title: "Other thread", providerId: "codex" });
      const output = "x".repeat(40_000);
      const result = service.addActivity(thread.id, "tool.result", "Terminal result", { tool: "jait.terminal", data: { output } });
      const transcript = `/api/threads/${thread.id}/activities`;
      const detail = `${transcript}/${result.id}/tool-details`;
      const page = await app.inject({ url: `${transcript}?view=transcript`, headers });
      expect(page.statusCode).toBe(200);
      expect(page.headers["cache-control"]).toBe("private, no-store");
      expect(page.json()).toMatchObject({ activities: [{ id: result.id, detailsDeferred: true }], olderCursor: null });
      expect(page.body).not.toContain(output);
      const full = await app.inject({ url: detail, headers });
      expect(full.statusCode).toBe(200);
      expect(full.headers["cache-control"]).toBe("private, no-store");
      expect(full.json()).toMatchObject({ activity: { id: result.id, payload: { data: { output } } } });
      const legacy = await app.inject({ url: transcript, headers });
      expect(legacy.json()).toEqual({ activities: [full.json().activity] });
      const trace = service.addActivity(thread.id, "context_flow", "Context", { rounds: [{ output }] });
      const contextUrl = `${transcript}/${trace.id}/context-flow`;
      const deferred = await app.inject({ url: `${transcript}?view=transcript&context=deferred`, headers });
      expect(deferred.json().activities.at(-1)).toMatchObject({ id: trace.id, detailsDeferred: true });
      expect(deferred.body).not.toContain(output);
      const context = await app.inject({ url: contextUrl, headers });
      expect(context.headers["cache-control"]).toBe("private, no-store");
      expect(context.json().activity.payload).toEqual({ rounds: [{ output }] });
      for (const [url, access] of [
        [detail, otherHeaders],
        [contextUrl, otherHeaders],
        [`${transcript}/${result.id}/context-flow`, headers],
        [`/api/threads/${other.id}/activities/${trace.id}/context-flow`, headers],
        [`/api/threads/${other.id}/activities/${result.id}/tool-details`, headers],
        [`${transcript}?view=transcript`, otherHeaders],
      ] as const) {
        expect((await app.inject({ url, headers: access })).statusCode).toBe(404);
      }
      expect((await app.inject({ url: `${transcript}?view=transcript&before=invalid`, headers })).statusCode).toBe(400);
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("reports owned persona thread runtime through profile and runtime reads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: new ProviderRegistry() });
    try {
      const headers = await authHeader(config.jwtSecret, "owner");
      const legacy = service.create({ userId: "owner", title: "Legacy", providerId: "codex" });
      service.savePersonaAgent("owner", { id: "member", chatThreadId: legacy.id });
      const modern = service.create({ userId: "owner", title: "Current", providerId: "codex", personaAgentId: "member" });
      const foreign = service.create({ userId: "foreign", title: "Foreign", providerId: "codex", personaAgentId: "member" });
      const runtimeUrl = `/api/threads/${modern.id}/runtime`;
      const expectProfile = async (activeTasks: number, liveState: string) => {
        const response = await app.inject({ method: "GET", url: "/api/persona-agents", headers });
        expect(response.statusCode).toBe(200);
        expect(response.json().agents).toEqual([expect.objectContaining({ id: "member", activeTasks, liveState })]);
      };
      await expectProfile(0, "idle");
      service.update(modern.id, { status: "running" });
      service.queueRestartRecovery();
      service.update(foreign.id, { status: "running" });
      await expectProfile(0, "queued");
      service.update(legacy.id, { status: "running" });
      await expectProfile(1, "running");
      service.update(modern.id, { status: "running" });
      const userMessage = service.addActivity(modern.id, "message", "Run", { role: "user" });
      service.addActivity(modern.id, "tool.approval", "Waiting", { requestId: "action", tool: "Tool" });
      service.addActivity(modern.id, "tool.approval-response", "Other", { requestId: "other" });
      await expectProfile(2, "waiting");
      const runtime = await app.inject({ method: "GET", url: runtimeUrl, headers });
      expect(runtime.json()).toEqual({ running: true, startedAt: userMessage.createdAt, state: "waiting" });
      service.addActivity(modern.id, "tool.approval-response", "Answered", { requestId: "action" });
      await expectProfile(2, "running");
      const foreignHeaders = await authHeader(config.jwtSecret, "foreign");
      expect((await app.inject({ method: "GET", url: runtimeUrl, headers: foreignHeaders })).statusCode).toBe(404);
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it.each([false, true])("persists interruption with immediate abort event = %s", async immediate => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const threadService = new ThreadService(db);
    const thread = threadService.create({ userId: "user-1", title: "Interrupted task", providerId: "codex", workingDirectory: process.cwd() });
    const provider = new MockThreadProvider(); const registry = new ProviderRegistry(); registry.register(provider);
    const app = Fastify(); const config = { ...loadConfig(), nodeEnv: "test" as const };
    registerThreadRoutes(app, config, { threadService, providerRegistry: registry });
    try {
      const headers = await authHeader(config.jwtSecret, "user-1");
      await app.inject({ method: "POST", url: `/api/threads/${thread.id}/start`, headers, payload: { message: "Work", titleTask: "" } });
      await waitFor(() => provider.sendTurn.mock.calls.length === 1);
      const sessionId = threadService.getById(thread.id)!.providerSessionId!;
      if (immediate) vi.spyOn(provider, "interruptTurn").mockImplementation(async () => {
        provider.emit({ type: "session.error", sessionId, error: "Aborted" });
      });
      const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/interrupt`, headers });
      expect(response.statusCode).toBe(200);
      expect(threadService.getById(thread.id)?.status).toBe("interrupted");
      provider.emit({ type: "turn.completed", sessionId });
      provider.emit({ type: "session.error", sessionId, error: "Aborted" });
      await new Promise(resolve => setTimeout(resolve, 10));
      expect(threadService.getById(thread.id)?.status).toBe("interrupted");
    } finally { await app.close(); sqlite.close(); }
  });

  it("resumes quota-failed work with the saved agent's new provider and default model", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const threadService = new ThreadService(db);
    threadService.savePersonaAgent("user-1", { id: "agent-1", name: "Builder", providerId: "claude-code", model: null, requiresApproval: true });
    const thread = threadService.create({ userId: "user-1", personaAgentId: "agent-1", title: "Fix parser", providerId: "codex", model: "old-model", workingDirectory: process.cwd(), branch: "fix/parser" });
    threadService.addActivity(thread.id, "message", "Fix parser", { role: "user", content: "Fix parser without changing the public API." });
    threadService.addActivity(thread.id, "message", "Progress", { role: "assistant", content: "Parser patched. Remaining: test the fix." });
    threadService.markError(thread.id, "Usage limit reached");
    const provider = new MockThreadProvider("claude-code");
    const registry = new ProviderRegistry();
    registry.register(provider);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "resume-secret" };
    registerThreadRoutes(app, config, { threadService, providerRegistry: registry });
    const headers = await authHeader(config.jwtSecret, "user-1");
    const foreign = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/resume`, headers: await authHeader(config.jwtSecret, "other-owner") });
    expect(foreign.statusCode).toBe(404);
    const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/resume`, headers });
    expect(response.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length === 1);
    expect(provider.startSessionCalls[0]).toMatchObject({ threadId: thread.id, model: undefined, mode: "full-access", workingDirectory: process.cwd() });
    const sent = (provider.sendTurn.mock.calls as unknown as Array<[string, string]>)[0]![1];
    expect(sent).toContain("Fix parser without changing the public API.");
    expect(sent).toContain("Remaining: test the fix.");
    expect(sent).toContain("verify side effects before repeating actions");
    expect(threadService.getById(thread.id)).toMatchObject({ providerId: "claude-code", model: null, branch: "fix/parser", status: "running", title: "Fix parser" });
    const duplicate = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/resume`, headers });
    expect(duplicate.statusCode).toBe(409);
    const otherWork = threadService.create({ userId: "user-1", personaAgentId: "agent-1", title: "Older task", providerId: "codex" });
    threadService.markError(otherWork.id, "Quota exhausted");
    const busyAgent = await app.inject({ method: "POST", url: `/api/threads/${otherWork.id}/resume`, headers });
    expect(busyAgent.statusCode).toBe(409);
    expect(threadService.getById(otherWork.id)?.status).toBe("error");
    expect(provider.startSessionCalls).toHaveLength(1);
    await app.close();
    sqlite.close();
  });

  it("continues a quota-failed persona thread on a newly picked provider with the user's message", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const threadService = new ThreadService(db);
    // The agent profile still points at the exhausted provider: the pick
    // sent with the user's message, not the profile, decides the switch.
    threadService.savePersonaAgent("user-1", { id: "agent-1", name: "Builder", providerId: "codex", model: null, requiresApproval: true });
    const thread = threadService.create({ userId: "user-1", personaAgentId: "agent-1", title: "Fix parser", providerId: "codex", model: "old-model", workingDirectory: process.cwd(), branch: "fix/parser" });
    threadService.addActivity(thread.id, "message", "Fix parser", { role: "user", content: "Fix parser without changing the public API." });
    threadService.addActivity(thread.id, "message", "Progress", { role: "assistant", content: "Parser patched. Remaining: test the fix." });
    threadService.markError(thread.id, "Usage limit reached");
    const provider = new MockThreadProvider("claude-code");
    const registry = new ProviderRegistry();
    registry.register(provider);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "resume-secret" };
    registerThreadRoutes(app, config, { threadService, providerRegistry: registry });
    try {
      const headers = await authHeader(config.jwtSecret, "user-1");
      const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/send`, headers, payload: {
        message: "Continue with the new provider please", providerId: "claude-code", model: "new-model", titleTask: "",
      } });
      expect(response.statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length === 1);
      expect(provider.startSessionCalls).toHaveLength(1);
      expect(provider.startSessionCalls[0]?.model).toBe("new-model");
      const sent = (provider.sendTurn.mock.calls as unknown as Array<[string, string]>)[0]![1];
      expect(sent).toContain("Fix parser without changing the public API.");
      expect(sent).toContain("Remaining: test the fix.");
      expect(sent).toContain("Continue with the new provider please");
      expect(threadService.getById(thread.id)).toMatchObject({
        providerId: "claude-code", model: "new-model", personaAgentId: "agent-1",
        branch: "fix/parser", status: "running", title: "Fix parser",
      });
    } finally { await app.close(); sqlite.close(); }
  });

  it("stops the old provider session when continuing a completed thread on a new provider", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const service = new ThreadService(db);
    service.savePersonaAgent("user-1", { id: "agent-1", name: "Builder", providerId: "codex", model: null, requiresApproval: true });
    const thread = service.create({ userId: "user-1", personaAgentId: "agent-1", title: "Parser work", providerId: "codex", model: "old-model", workingDirectory: process.cwd(), branch: "fix/parser" });
    const codex = new MockThreadProvider("codex");
    const stopSession = vi.spyOn(codex, "stopSession");
    const claude = new MockThreadProvider("claude-code");
    const registry = new ProviderRegistry(); registry.register(codex); registry.register(claude);
    const app = Fastify(); const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "switch-secret" };
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry });
    try {
      const headers = await authHeader(config.jwtSecret, "user-1");
      const first = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/start`, headers,
        payload: { message: "Remember the parser accepts UTF-8", titleTask: "" } });
      expect(first.statusCode).toBe(200);
      await waitFor(() => codex.sendTurn.mock.calls.length === 1);
      const sessionId = service.getById(thread.id)!.providerSessionId!;
      codex.emit({ type: "turn.completed", sessionId });
      await waitFor(() => service.getById(thread.id)?.status === "completed");
      const switched = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/send`, headers,
        payload: { message: "Continue on the new provider", providerId: "claude-code", model: "new-model", titleTask: "" } });
      expect(switched.statusCode).toBe(200);
      await waitFor(() => claude.sendTurn.mock.calls.length === 1);
      expect(stopSession).toHaveBeenCalledWith(sessionId);
      expect(claude.startSessionCalls).toHaveLength(1);
      expect(claude.startSessionCalls[0]?.model).toBe("new-model");
      const sent = (claude.sendTurn.mock.calls as unknown as Array<[string, string]>)[0]![1];
      expect(sent).toContain("Remember the parser accepts UTF-8");
      expect(sent).toContain("Continue on the new provider");
      expect(service.getById(thread.id)).toMatchObject({
        providerId: "claude-code", model: "new-model", personaAgentId: "agent-1", status: "running",
      });
    } finally { await app.close(); sqlite.close(); }
  });

  it("resumes a quota-failed persona thread on the provider picked with the resume request", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const threadService = new ThreadService(db);
    // The saved agent still points at the exhausted provider; the pick
    // sent with the resume request, not the profile, decides the switch.
    threadService.savePersonaAgent("user-1", { id: "agent-1", name: "Builder", providerId: "codex", model: "old-agent-model", requiresApproval: true });
    const thread = threadService.create({ userId: "user-1", personaAgentId: "agent-1", title: "Fix parser", providerId: "codex", model: "old-model", workingDirectory: process.cwd(), branch: "fix/parser" });
    threadService.addActivity(thread.id, "message", "Fix parser", { role: "user", content: "Fix parser without changing the public API." });
    threadService.markError(thread.id, "Usage limit reached");
    const provider = new MockThreadProvider("claude-code");
    const registry = new ProviderRegistry();
    registry.register(provider);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "resume-pick-secret" };
    registerThreadRoutes(app, config, { threadService, providerRegistry: registry });
    try {
      const response = await app.inject({
        method: "POST",
        url: `/api/threads/${thread.id}/resume`,
        headers: await authHeader(config.jwtSecret, "user-1"),
        payload: {
          message: "Use the new provider and finish the parser fix",
          displayContent: "Use the new provider and finish the parser fix",
          providerId: "claude-code",
          model: "new-model",
        },
      });
      expect(response.statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length >= 1);
      const sent = String(provider.sendTurn.mock.calls[0]?.[1] ?? "");
      expect(sent).toContain("Use the new provider and finish the parser fix");
      expect(threadService.getById(thread.id)).toMatchObject({
        providerId: "claude-code",
        model: "new-model",
        personaAgentId: "agent-1",
        branch: "fix/parser",
      });
    } finally { await app.close(); sqlite.close(); }
  });

  it("keeps the previous provider when the newly picked provider is unavailable", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    service.savePersonaAgent("user-1", { id: "agent-1", name: "Builder", providerId: "codex", model: null, requiresApproval: true });
    const thread = service.create({ userId: "user-1", personaAgentId: "agent-1", title: "Fix", providerId: "codex", model: "old-model", workingDirectory: process.cwd() });
    service.markError(thread.id, "Usage limit reached");
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "switch-secret" };
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: new ProviderRegistry() });
    try {
      const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/send`, headers: await authHeader(config.jwtSecret, "user-1"), payload: {
        message: "Continue please", providerId: "claude-code", model: "new-model", titleTask: "",
      } });
      expect(response.statusCode).toBe(400);
      expect(service.getById(thread.id)).toMatchObject({
        status: "error", error: "Usage limit reached", providerId: "codex", model: "old-model", personaAgentId: "agent-1",
      });
    } finally { await app.close(); sqlite.close(); }
  });

  it("keeps failed work stopped when the newly selected provider is unavailable", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    service.savePersonaAgent("user-1", { id: "agent-1", name: "Builder", providerId: "claude-code", model: "new-model" });
    const thread = service.create({ userId: "user-1", personaAgentId: "agent-1", title: "Fix", providerId: "codex" });
    service.markError(thread.id, "Quota exhausted");
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "resume-secret" };
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: new ProviderRegistry() });
    const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/resume`, headers: await authHeader(config.jwtSecret, "user-1") });
    expect(response.statusCode).toBe(400);
    expect(service.getById(thread.id)).toMatchObject({ status: "error", error: "Quota exhausted", providerId: "codex" });
    await app.close();
    sqlite.close();
  });

  it("automatically continues a running thread after a gateway restart with saved context", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const threadService = new ThreadService(db);
    const userService = new UserService(db);
    const user = userService.createUser("restart-owner", "password123");
    const thread = threadService.create({ title: "Fix the bug", providerId: "codex", userId: user.id,
      workingDirectory: process.cwd(), model: "test-model", kind: "delegation" });
    threadService.addActivity(thread.id, "message", "Fix the bug", { role: "user", content: "Fix the bug" });
    threadService.addActivity(thread.id, "message", "Patched parser", { role: "assistant", content: "Patched parser; still need validation." + "x".repeat(16000) + "Remaining: run tests." });
    threadService.markRunning(thread.id, "lost-session");
    const provider = new MockThreadProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const, jwtSecret: "recovery-test-secret" };
    threadService.queueRestartRecovery();
    registerThreadRoutes(app, config, { threadService, providerRegistry, userService });
    const recover = (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns;
    await recover();
    await waitFor(() => provider.sendTurn.mock.calls.length > 0);
    expect(provider.startSessionCalls).toHaveLength(1);
    expect(provider.startSessionCalls[0]).toMatchObject({ threadId: thread.id, mode: "full-access", model: "test-model", workingDirectory: process.cwd() });
    const sent = (provider.sendTurn.mock.calls as unknown as Array<[string, string]>)[0]![1];
    expect(sent).toContain("Fix the bug");
    expect(sent).toContain("Patched parser; still need validation.");
    expect(sent).toContain("Remaining: run tests.");
    expect(sent).toContain("verify side effects before repeating actions");
    expect(threadService.getById(thread.id)?.status).toBe("running");
    await recover();
    expect(provider.startSessionCalls).toHaveLength(1);
    await app.close();
    sqlite.close();
  });

  it("leaves idle, completed, manually interrupted and ownerless threads stopped", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("stopped-owner", "password123");
    const provider = new MockThreadProvider();
    const registry = new ProviderRegistry();
    registry.register(provider);
    for (const status of ["idle", "completed", "interrupted"] as const) {
      const thread = service.create({ title: status, providerId: "codex", userId: user.id });
      service.update(thread.id, { status });
    }
    const orphan = service.create({ title: "ownerless", providerId: "codex" });
    service.markRunning(orphan.id, "lost");
    const app = Fastify();
    service.queueRestartRecovery();
    registerThreadRoutes(app, { ...loadConfig(), nodeEnv: "test" }, { threadService: service, providerRegistry: registry, userService: users });
    await (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns();
    expect(provider.startSessionCalls).toHaveLength(0);
    expect(service.listPendingRecovery()).toHaveLength(0);
    await app.close();
    sqlite.close();
  });

  it("keeps recovery durable while a provider is offline without exhausting crash attempts", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("offline-owner", "password123");
    const thread = service.create({ title: "Work", providerId: "codex", userId: user.id, workingDirectory: process.cwd() });
    service.markRunning(thread.id, "lost");
    const provider = new MockThreadProvider();
    const available = vi.spyOn(provider, "checkAvailability").mockResolvedValue(false);
    const registry = new ProviderRegistry();
    registry.register(provider);
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    let app = Fastify();
    service.queueRestartRecovery();
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry, userService: users });
    for (let i = 0; i < 4; i++) await (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns();
    expect(service.getRecovery(thread.id)).toMatchObject({ pending: true, attempts: 0 });
    expect(provider.startSessionCalls).toHaveLength(0);
    await app.close();
    app = Fastify();
    const restored = new ThreadService(db);
    restored.queueRestartRecovery();
    registerThreadRoutes(app, config, { threadService: restored, providerRegistry: registry, userService: users });
    available.mockResolvedValue(true);
    await (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns();
    await waitFor(() => provider.sendTurn.mock.calls.length === 1);
    expect(restored.getById(thread.id)?.status).toBe("running");
    expect(restored.getRecovery(thread.id)).toMatchObject({ attempts: 1, pending: false });
    provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
    await waitFor(() => restored.getById(thread.id)?.status === "completed");
    expect(restored.getRecovery(thread.id)).toBeUndefined();
    await app.close();
    sqlite.close();
  });

  it("automatically continues an execution-blocked thread with the blocker evidence", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("blocked-owner", "password123");
    const thread = service.create({ title: "Blocked work", providerId: "codex", userId: user.id, workingDirectory: process.cwd() });
    service.markRunning(thread.id, "blocked-session");
    service.markError(thread.id, "Execution blocked: the same tool failure persisted after two retries. Fix the underlying cause before resuming.");
    expect(service.getRecovery(thread.id)).toMatchObject({ pending: true, attempts: 0, staleProviderSessionId: "blocked-session" });
    const provider = new MockThreadProvider();
    const registry = new ProviderRegistry();
    registry.register(provider);
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    const app = Fastify();
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry, userService: users });
    await (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns();
    await waitFor(() => provider.sendTurn.mock.calls.length === 1);
    expect(service.getById(thread.id)?.status).toBe("running");
    const sent = String(provider.sendTurn.mock.calls[0]?.[1] ?? "");
    expect(sent).toContain("execution guard");
    expect(sent).toContain("the same tool failure persisted");
    expect(sent).toContain("Do NOT repeat the identical failing tool call");
    provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
    await waitFor(() => service.getById(thread.id)?.status === "completed");
    expect(service.getRecovery(thread.id)).toBeUndefined();
    await app.close();
    sqlite.close();
  });

  it("stops automatic continuation after repeated execution blocks", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("blocked-loop-owner", "password123");
    const thread = service.create({ title: "Looping blocked work", providerId: "codex", userId: user.id, workingDirectory: process.cwd() });
    for (let i = 0; i < 3; i++) {
      service.markRunning(thread.id, "blocked-session");
      service.markError(thread.id, "Execution blocked: fixture.");
      expect(service.claimRecovery(thread.id)).toBe(true);
    }
    // The third continuation blocks again: queued with attempts exhausted.
    service.markRunning(thread.id, "blocked-session");
    service.markError(thread.id, "Execution blocked: fixture.");
    expect(service.getRecovery(thread.id)).toMatchObject({ pending: true, attempts: 3 });
    const provider = new MockThreadProvider();
    const registry = new ProviderRegistry();
    registry.register(provider);
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    const app = Fastify();
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry, userService: users });
    await (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns();
    expect(provider.startSessionCalls).toHaveLength(0);
    expect(service.getById(thread.id)).toMatchObject({
      status: "error",
      error: expect.stringContaining("Automatic continuation stopped after repeated execution blocks (fixture)"),
    });
    expect(service.getRecovery(thread.id)).toBeUndefined();
    await app.close();
    sqlite.close();
  });

  it("bounds repeated gateway crashes and recovers a crash between claim and start", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("loop-owner", "password123");
    const thread = service.create({ title: "Work", providerId: "codex", userId: user.id, workingDirectory: process.cwd() });
    service.markRunning(thread.id, "lost");
    service.queueRestartRecovery();
    expect(service.claimRecovery(thread.id)).toBe(true); // simulate process dying before startSession
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    for (let i = 0; i < 3; i++) {
      const app = Fastify();
      const provider = new MockThreadProvider();
      const registry = new ProviderRegistry();
      registry.register(provider);
      const restored = new ThreadService(db);
      restored.queueRestartRecovery();
      registerThreadRoutes(app, config, { threadService: restored, providerRegistry: registry, userService: users });
      await (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns();
      if (i < 2) {
        await waitFor(() => provider.sendTurn.mock.calls.length === 1);
        expect(restored.getById(thread.id)?.status).toBe("running");
      } else {
        expect(provider.startSessionCalls).toHaveLength(0);
        expect(restored.getById(thread.id)).toMatchObject({ status: "error", error: expect.stringContaining("repeated gateway failures") });
      }
      await app.close();
    }
    sqlite.close();
  });

  it("cancels recovery when the user stops it during session startup", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("cancel-owner", "password123");
    const thread = service.create({ title: "Work", providerId: "codex", userId: user.id, workingDirectory: process.cwd() });
    service.markRunning(thread.id, "lost");
    const provider = new MockThreadProvider();
    const start = provider.startSession.bind(provider);
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const starting = vi.spyOn(provider, "startSession").mockImplementation(async (options) => { await gate; return start(options); });
    const stopping = vi.spyOn(provider, "stopSession");
    const registry = new ProviderRegistry();
    registry.register(provider);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    service.queueRestartRecovery();
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry, userService: users });
    const recovering = (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns();
    await waitFor(() => starting.mock.calls.length === 1);
    const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/stop`, headers: await authHeader(config.jwtSecret, user.id) });
    expect(response.statusCode).toBe(200);
    release();
    await recovering;
    expect(stopping).toHaveBeenCalledWith("mock-session-1");
    expect(provider.sendTurn).not.toHaveBeenCalled();
    expect(service.getById(thread.id)?.status).toBe("interrupted");
    expect(service.getRecovery(thread.id)).toBeUndefined();
    await app.close();
    sqlite.close();
  });

  it("checkpoints partial streamed progress and replaces it with the final assistant message", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const provider = new MockThreadProvider();
    const registry = new ProviderRegistry();
    registry.register(provider);
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry });
    const thread = service.create({ title: "Work", providerId: "codex", userId: "stream-owner", workingDirectory: process.cwd() });
    await app.inject({ method: "POST", url: `/api/threads/${thread.id}/start`, headers: await authHeader(config.jwtSecret, "stream-owner"), payload: {} });
    provider.emit({ type: "token", sessionId: "mock-session-1", content: "Partial progress" });
    expect(new ThreadService(db).getActivities(thread.id).some((activity) => activity.payload && (activity.payload as { content?: string }).content === "Partial progress")).toBe(true);
    provider.emit({ type: "message", sessionId: "mock-session-1", role: "assistant", content: "Partial progress finished." });
    const messages = service.getActivities(thread.id).filter((activity) => activity.kind === "message");
    expect(messages).toHaveLength(1);
    expect(messages[0]?.payload).toMatchObject({ content: "Partial progress finished." });
    await app.close();
    sqlite.close();
  });

  it("waits for the original remote node and stops its surviving session before replacing it", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const service = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("remote-restart-owner", "password123");
    const thread = service.create({ title: "Remote work", providerId: "codex", userId: user.id, workingDirectory: process.cwd() });
    service.markRunning(thread.id, "old-remote-session");
    service.update(thread.id, { executionNodeId: "original-node", executionNodeName: "Original node" });
    const localProvider = new MockThreadProvider();
    const registry = new ProviderRegistry();
    registry.register(localProvider);
    let connected = false;
    const node = { id: "original-node", name: "Original node", providers: ["codex"] };
    const proxy = vi.fn(async (_nodeId: string, op: string) => op === "send-turn" ? { completed: true } : { ok: true, stopped: false });
    const ws = { getFsNodes: () => connected ? [node] : [], findNodeByDeviceId: () => connected ? node : null,
      proxyProviderOp: proxy, broadcastAll: vi.fn() } as unknown as WsControlPlane;
    const app = Fastify();
    const config = { ...loadConfig(), nodeEnv: "test" as const };
    service.queueRestartRecovery();
    registerThreadRoutes(app, config, { threadService: service, providerRegistry: registry, userService: users, ws });
    const recover = (app as typeof app & { recoverInterruptedThreadTurns: () => Promise<number> }).recoverInterruptedThreadTurns;
    await recover();
    expect(localProvider.startSessionCalls).toHaveLength(0);
    expect(service.getRecovery(thread.id)).toMatchObject({ pending: true, attempts: 0 });
    connected = true;
    await recover();
    await waitFor(() => proxy.mock.calls.some(([, op]) => op === "send-turn"));
    expect(proxy.mock.calls.slice(0, 2).map(([, op]) => op)).toEqual(["stop-session", "start-session"]);
    expect(proxy).toHaveBeenCalledWith("original-node", "stop-session", { sessionId: "old-remote-session" }, 15_000);
    expect(localProvider.startSessionCalls).toHaveLength(0);
    await waitFor(() => service.getById(thread.id)?.status === "completed");
    await app.close();
    sqlite.close();
  });

  it("creates threads in idle state until a provider session actually starts", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider());

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const response = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Helper", providerId: "codex", kind: "delegation" },
    });

    expect(response.statusCode).toBe(201);
    expect(response.json()).toMatchObject({
      title: "Helper",
      status: "idle",
      providerSessionId: null,
    });

    await app.close();
    sqlite.close();
  });

  it("persists agent profiles and links threads only for their owner", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider());
    registerThreadRoutes(app, config, { threadService: new ThreadService(db), providerRegistry });
    const owner = await authHeader(config.jwtSecret, "owner");
    const other = await authHeader(config.jwtSecret, "other");
    const profile = {
      name: "Researcher", persona: "Find evidence", avatar: "🦉", providerId: "codex",
      repositoryIds: [], skillIds: ["research"], schedule: { kind: "adaptive", rules: "" },
      allowedTools: [], requiresApproval: true, notificationChannels: [], notificationEvents: [], paused: true,
    };
    const saved = await app.inject({ method: "PUT", url: "/api/persona-agents/agent-1", headers: owner, payload: profile });
    expect(saved.statusCode).toBe(200);
    expect(saved.json()).toMatchObject({ id: "agent-1", name: "Researcher", skillIds: ["research"], requiresApproval: false });
    const list = await app.inject({ method: "GET", url: "/api/persona-agents", headers: owner });
    expect(list.json().agents).toHaveLength(1);
    const otherList = await app.inject({ method: "GET", url: "/api/persona-agents", headers: other });
    expect(otherList.json().agents).toHaveLength(0);
    const report = await app.inject({ method: "PUT", url: "/api/persona-agents/agent-2", headers: owner,
      payload: { ...profile, name: "Assistant", role: "Analyst", reportsToId: "agent-1" } });
    expect(report.statusCode).toBe(200);
    expect(report.json()).toMatchObject({ role: "Analyst", reportsToId: "agent-1" });
    const cycle = await app.inject({ method: "PUT", url: "/api/persona-agents/agent-1", headers: owner,
      payload: { ...profile, reportsToId: "agent-2" } });
    expect(cycle.statusCode).toBe(400);
    const selfReport = await app.inject({ method: "PUT", url: "/api/persona-agents/agent-1", headers: owner,
      payload: { ...profile, reportsToId: "agent-1" } });
    expect(selfReport.statusCode).toBe(400);
    await app.inject({ method: "PUT", url: "/api/persona-agents/other-agent", headers: other, payload: profile });
    const crossUserManager = await app.inject({ method: "PUT", url: "/api/persona-agents/agent-2", headers: owner,
      payload: { ...profile, reportsToId: "other-agent" } });
    expect(crossUserManager.statusCode).toBe(400);
    const denied = await app.inject({ method: "POST", url: "/api/threads", headers: other,
      payload: { title: "Unauthorized", providerId: "codex", personaAgentId: "agent-1" } });
    expect(denied.statusCode).toBe(400);
    const created = await app.inject({ method: "POST", url: "/api/threads", headers: owner,
      payload: { title: "Research", providerId: "codex", personaAgentId: "agent-1", runtimeMode: "supervised" } });
    expect(created.statusCode).toBe(201);
    expect(created.json()).toMatchObject({ personaAgentId: "agent-1" });
    expect(created.json()).not.toHaveProperty("runtimeMode");
    const removed = await app.inject({ method: "DELETE", url: "/api/persona-agents/agent-1", headers: owner });
    expect(removed.statusCode).toBe(200);
    const remaining = await app.inject({ method: "GET", url: "/api/persona-agents", headers: owner });
    expect(remaining.json().agents).toMatchObject([{ id: "agent-2", reportsToId: null }]);
    const thread = await app.inject({ method: "GET", url: `/api/threads/${created.json().id}`, headers: owner });
    expect(thread.json().personaAgentId).toBeNull();
    await app.close();
    sqlite.close();
  });

  it("triggers manual self-checks for one agent or all agents with ownership and halt checks", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider());
    const agentControl = new AgentControlService(db);
    const triggerAgent = vi.fn(async (userId: string, agentId: string) => (
      userId === "owner" && agentId === "agent-1"
        ? { status: "started" as const, choice: "review" as const, threadId: "self-check-thread-1" }
        : { status: "not_found" as const }
    ));
    const triggerAll = vi.fn(() => ({
      summary: { status: "started" as const, queued: 2, skippedPaused: 1, skippedBusy: 0, skippedInProgress: 0 },
      done: Promise.resolve(),
    }));
    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      agentControl,
      personaSelfCheck: { triggerAgent, triggerAll } as unknown as Parameters<typeof registerThreadRoutes>[2]["personaSelfCheck"],
    });
    const owner = await authHeader(config.jwtSecret, "owner");
    const other = await authHeader(config.jwtSecret, "other");

    const one = await app.inject({ method: "POST", url: "/api/persona-agents/agent-1/self-check", headers: owner });
    expect(one.statusCode).toBe(200);
    expect(one.json()).toEqual({ status: "started", choice: "review", threadId: "self-check-thread-1" });
    expect(triggerAgent).toHaveBeenCalledWith("owner", "agent-1");

    const foreign = await app.inject({ method: "POST", url: "/api/persona-agents/agent-1/self-check", headers: other });
    expect(foreign.statusCode).toBe(404);

    const all = await app.inject({ method: "POST", url: "/api/persona-agents/self-check", headers: owner });
    expect(all.statusCode).toBe(202);
    expect(all.json()).toEqual({ status: "started", queued: 2, skippedPaused: 1, skippedBusy: 0, skippedInProgress: 0 });
    expect(triggerAll).toHaveBeenCalledWith("owner");

    await agentControl.halt("owner", { reason: "Maintenance" });
    const haltedOne = await app.inject({ method: "POST", url: "/api/persona-agents/agent-1/self-check", headers: owner });
    expect(haltedOne.statusCode).toBe(409);
    const haltedAll = await app.inject({ method: "POST", url: "/api/persona-agents/self-check", headers: owner });
    expect(haltedAll.statusCode).toBe(409);

    await app.close();
    sqlite.close();
  });

  it("preserves chat and team references in persisted start and follow-up messages", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider());
    registerThreadRoutes(app, config, { threadService, providerRegistry });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const segments = [
      { type: "text", text: "See " },
      { type: "chat", sessionId: "referenced-chat", name: "Earlier chat", avatar: "Pixel" },
      { type: "team", roomId: "referenced-room", name: "Earlier team", avatars: ["Nova", "Atlas"] },
      { type: "text", text: " please" },
    ];
    const first = threadService.create({
      userId: "user-1", title: "First", providerId: "codex", workingDirectory: process.cwd(),
    });
    const started = await app.inject({
      method: "POST", url: `/api/threads/${first.id}/start`, headers,
      payload: { message: "See earlier chat please", displaySegments: segments, titleTask: "" },
    });
    expect(started.statusCode).toBe(200);
    expect(threadService.getActivities(first.id).find((activity) => activity.kind === "message")?.payload)
      .toMatchObject({ displaySegments: segments });

    const second = threadService.create({
      userId: "user-1", title: "Second", providerId: "codex", workingDirectory: process.cwd(),
    });
    threadService.update(second.id, { status: "completed", providerSessionId: "mock-session-1" });
    const sent = await app.inject({
      method: "POST", url: `/api/threads/${second.id}/send`, headers,
      payload: { message: "See earlier chat please", displaySegments: segments },
    });
    expect(sent.statusCode).toBe(200);
    expect(threadService.getActivities(second.id).find((activity) => activity.kind === "message")?.payload)
      .toMatchObject({ displaySegments: segments });

    await app.close();
    sqlite.close();
  });

  it("creates a literal jait thread when jait is selected", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("thread-user", "secret");
    users.updateSettings(user.id, { chatProvider: "jait" });
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider("jait"));

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      userService: users,
    });

    const headers = await authHeader(config.jwtSecret, user.id);
    const response = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Helper", providerId: "jait", kind: "delegation" },
    });

    expect(response.statusCode).toBe(201);
    expect(response.json()).toMatchObject({
      title: "Helper",
      providerId: "jait",
      status: "idle",
      providerSessionId: null,
    });

    await app.close();
    sqlite.close();
  });

  it("creates threads from the selected chat provider, model, and runtime mode by default", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const users = new UserService(db);
    const sessionState = new SessionStateService(db);
    const user = users.createUser("selected-defaults-user", "secret");
    // The account-level default points at a provider that is not even registered:
    // it must never be what a spawned thread runs on. Only the choice made in the
    // chat itself counts.
    users.updateSettings(user.id, { chatProvider: "ollama" });
    sessionState.set("session-selected-defaults", {
      "chat.provider": "codex",
      "chat.providerRuntimeMode": "supervised",
      "chat.cliModels": { codex: "gpt-5-codex" },
    });
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider("codex"));

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      userService: users,
      sessionState,
    });

    const headers = await authHeader(config.jwtSecret, user.id);
    const response = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Helper", sessionId: "session-selected-defaults", kind: "delegation" },
    });

    expect(response.statusCode).toBe(201);
    expect(response.json()).toMatchObject({
      title: "Helper",
      providerId: "codex",
      model: "gpt-5-codex",
      status: "idle",
      providerSessionId: null,
    });

    await app.close();
    sqlite.close();
  });

  it("carries the requested reasoning effort from create through to the provider session", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("effort-user", "secret");
    users.updateSettings(user.id, { chatProvider: "claude-code" });
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("claude-code");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, { threadService, providerRegistry, userService: users });

    const headers = await authHeader(config.jwtSecret, user.id);
    const created = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: {
        title: "Helper",
        providerId: "claude-code",
        reasoningEffort: "xhigh",
        workingDirectory: process.cwd(),
      },
    });

    expect(created.statusCode).toBe(201);
    expect(created.json()).toMatchObject({ reasoningEffort: "xhigh" });

    const started = await app.inject({
      method: "POST",
      url: `/api/threads/${created.json().id}/start`,
      headers,
      payload: { message: "inspect ui", titleTask: "" },
    });

    expect(started.statusCode).toBe(200);
    await waitFor(() => provider.startSessionCalls.length >= 1);
    expect(provider.startSessionCalls[0]?.reasoningEffort).toBe("xhigh");

    await app.close();
    sqlite.close();
  });

  it("inherits the chat's reasoning effort when create doesn't name one", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const users = new UserService(db);
    const sessionState = new SessionStateService(db);
    const user = users.createUser("effort-inherit-user", "secret");
    users.updateSettings(user.id, { chatProvider: "ollama" });
    sessionState.set("session-effort", { "chat.provider": "codex", "chat.reasoningEffort": "high" });
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider("codex"));

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      userService: users,
      sessionState,
    });

    const headers = await authHeader(config.jwtSecret, user.id);
    const response = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Helper", sessionId: "session-effort" },
    });

    expect(response.statusCode).toBe(201);
    expect(response.json()).toMatchObject({ reasoningEffort: "high" });

    await app.close();
    sqlite.close();
  });

  it("rejects a malformed reasoning effort rather than forwarding it", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("effort-bad-user", "secret");
    users.updateSettings(user.id, { chatProvider: "codex" });
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider("codex"));

    registerThreadRoutes(app, config, { threadService, providerRegistry, userService: users });

    const headers = await authHeader(config.jwtSecret, user.id);
    const response = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Helper", providerId: "codex", reasoningEffort: "high --dangerously" },
    });

    expect(response.statusCode).toBe(201);
    expect(response.json().reasoningEffort).toBeNull();

    await app.close();
    sqlite.close();
  });

  it("starts a literal jait thread when jait is selected", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("thread-user", "secret");
    users.updateSettings(user.id, { chatProvider: "jait" });
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("jait");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      userService: users,
    });

    const headers = await authHeader(config.jwtSecret, user.id);
    const thread = threadService.create({
      userId: user.id,
      title: "Helper",
      providerId: "jait",
      workingDirectory: process.cwd(),
    });
    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "inspect ui", titleTask: "" },
    });

    expect(response.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);
    expect(provider.sendTurn.mock.calls[0]?.[0]).toBe("mock-session-1");
    expectThreadTurnMessage(provider.sendTurn.mock.calls[0]?.[1], "inspect ui");
    expect(provider.sendTurn.mock.calls[0]?.[2]).toBeUndefined();

    await app.close();
    sqlite.close();
  });

  it("sends selected native instructions on start and follow-up without changing the user transcript", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    const app = Fastify();
    try {
      migrateDatabase(sqlite);
      const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
      const threadService = new ThreadService(db);
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("codex");
      providerRegistry.register(provider);
      const skillRegistry = new SkillRegistry();
      await skillRegistry.discover([{ path: fileURLToPath(new URL("../../skills", import.meta.url)), source: "bundled" }]);
      registerThreadRoutes(app, config, { threadService, providerRegistry, skillRegistry });
      const headers = await authHeader(config.jwtSecret, "user-1");
      const thread = threadService.create({
        userId: "user-1", title: "Workflows", providerId: "codex", workingDirectory: process.cwd(),
      });
      const request = (action: string, message: string) => app.inject({
        method: "POST", url: `/api/threads/${thread.id}/${action}`, headers,
        payload: { message, titleTask: "" },
      });

      const first = "Show my Messenger inbox";
      expect((await request("start", first)).statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length > 0);
      expect(provider.sendTurn).toHaveBeenCalledWith("mock-session-1", expect.stringContaining("messenger.rooms"), undefined);
      expect(provider.sendTurn).not.toHaveBeenCalledWith("mock-session-1", expect.stringContaining("email_accounts"), undefined);
      provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
      const second = "Zeige meine Besprechungsnotizen";
      expect((await request("send", second)).statusCode).toBe(200);
      expect(provider.sendTurn).toHaveBeenLastCalledWith("mock-session-1", expect.stringContaining("meeting.notes.read"), undefined);
      const messages = threadService.getActivities(thread.id).filter(a => a.kind === "message").map(a => a.summary);
      expect(messages).toEqual(expect.arrayContaining([first, second]));
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("prepends the auto-matched skills discovery block on the first thread turn", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("codex");
    providerRegistry.register(provider);
    const skillRegistry = new SkillRegistry();
    skillRegistry.add({
      id: "word-docx",
      name: "Word / DOCX",
      description: "Handle DOCX files without formatting drift.",
      filePath: "C:/skills/word-docx/SKILL.md",
      source: "user",
      enabled: true,
    });

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      skillRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "DOCX helper",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "Inspect the DOCX template", titleTask: "" },
    });

    expect(response.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);
    const turnMessage = provider.sendTurn.mock.calls.at(-1)?.[1] as string;
    // Discovery-first contract: no eager catalog with file paths and no
    // routing summary — just the lazy <skillDiscovery> instruction. The
    // matched skill is named in the skill.active activity, not the prompt.
    expect(turnMessage).toContain("<skillDiscovery>");
    expect(turnMessage).toContain("skills.search");
    expect(turnMessage).not.toContain("Word / DOCX");
    expect(turnMessage).not.toContain("<orchestration>");
    expect(turnMessage).toContain("Inspect the DOCX template");
    expect(turnMessage).not.toContain("<available_skills>");
    expect(turnMessage).not.toContain("C:/skills/word-docx/SKILL.md");

    await app.close();
    sqlite.close();
  });

  it("uses thread-specific pinned skills when provided", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("codex");
    providerRegistry.register(provider);
    const skillRegistry = new SkillRegistry();
    skillRegistry.add({
      id: "word-docx",
      name: "Word / DOCX",
      description: "Handle DOCX files without formatting drift.",
      filePath: "C:/skills/word-docx/SKILL.md",
      source: "user",
      enabled: true,
    });
    skillRegistry.add({
      id: "browser-research",
      name: "Browser Research",
      description: "Use the browser for deep web research.",
      filePath: "C:/skills/browser-research/SKILL.md",
      source: "user",
      enabled: true,
    });

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      skillRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "DOCX helper",
      providerId: "codex",
      workingDirectory: process.cwd(),
      skillIds: ["word-docx"],
    });

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "Inspect the template", titleTask: "" },
    });

    expect(response.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);
    const turnMessage = provider.sendTurn.mock.calls.at(-1)?.[1] as string;
    // Only the pinned skill activates the discovery block; neither skill is
    // named in the prompt or leaks its file path — skills are discovered
    // lazily. The pinned skill is named in the skill.active activity.
    expect(turnMessage).toContain("<skillDiscovery>");
    expect(turnMessage).not.toContain("Word / DOCX");
    expect(turnMessage).not.toContain("Browser Research");
    expect(turnMessage).not.toContain("C:/skills/");
    const skillActivity = threadService.getActivities(thread.id).find((a) => a.kind === "skill.active");
    expect(skillActivity?.summary).toContain("Word / DOCX");
    expect(skillActivity?.summary).not.toContain("Browser Research");

    await app.close();
    sqlite.close();
  });

  it("starts and sends turns through claude-code threads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("claude-code");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const createResponse = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Claude helper", providerId: "claude-code", kind: "delegation" },
    });

    expect(createResponse.statusCode).toBe(201);
    const thread = createResponse.json() as { id: string };

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "inspect ui", titleTask: "" },
    });

    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);
    expect(provider.sendTurn.mock.calls[0]?.[0]).toBe("mock-session-1");
    expectThreadTurnMessage(provider.sendTurn.mock.calls[0]?.[1], "inspect ui");
    expect(provider.sendTurn.mock.calls[0]?.[2]).toBeUndefined();

    threadService.update(thread.id, {
      status: "completed",
      error: null,
      completedAt: new Date().toISOString(),
    });

    const sendResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/send`,
      headers,
      payload: { message: "address the follow-up" },
    });

    expect(sendResponse.statusCode).toBe(200);
    expect(provider.sendTurn.mock.calls[1]?.[0]).toBe("mock-session-1");
    expectThreadTurnMessage(provider.sendTurn.mock.calls[1]?.[1], "address the follow-up");
    expect(provider.sendTurn.mock.calls[1]?.[2]).toBeUndefined();

    await app.close();
    sqlite.close();
  });

  it.each(["after", "before"] as const)("settles a queued intervention turn that completes %s sendTurn returns", async (timing) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("claude-code");
    providerRegistry.register(provider);
    const onThreadTurnSettled = vi.fn();

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      onThreadTurnSettled,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const createResponse = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Claude helper", providerId: "claude-code", kind: "delegation" },
    });
    const thread = createResponse.json() as { id: string };

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "inspect ui", titleTask: "" },
    });

    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    const completeTurn = () => provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
    if (timing === "before") {
      provider.sendTurn.mockImplementationOnce(async () => { completeTurn(); });
    }

    const resume = await interventionRunResumeRegistry.resumeThread(
      thread.id,
      "User completed intervention on browser session bs_123. Note: Continue from the current page.",
    );
    expect(resume).toEqual({ status: "queued" });

    completeTurn();

    await waitFor(() => provider.sendTurn.mock.calls.length >= 2);
    expect(provider.sendTurn).toHaveBeenNthCalledWith(
      2,
      "mock-session-1",
      "User completed intervention on browser session bs_123. Note: Continue from the current page.",
    );
    if (timing === "after") {
      expect(threadService.getById(thread.id)?.status).toBe("running");
      completeTurn();
    }

    await waitFor(() => onThreadTurnSettled.mock.calls.length > 0);
    expect(onThreadTurnSettled).toHaveBeenCalledExactlyOnceWith(thread.id);
    expect(threadService.getById(thread.id)).toMatchObject({
      status: "completed", providerSessionId: "mock-session-1", completedAt: expect.any(String),
    });

    await app.close();
    sqlite.close();
  });

  it("preserves a queued intervention message when its flush send fails", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("claude-code");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const createResponse = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Claude helper", providerId: "claude-code", kind: "delegation" },
    });
    const thread = createResponse.json() as { id: string };

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "inspect ui", titleTask: "" },
    });
    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    const note = "User completed intervention on browser session bs_123. Note: Continue from the current page.";
    const resume = await interventionRunResumeRegistry.resumeThread(thread.id, note);
    expect(resume).toEqual({ status: "queued" });

    provider.sendTurn.mockRejectedValueOnce(new Error("Session mock-session-1 not found"));
    provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });

    await waitFor(() => threadService.getById(thread.id)?.status === "error");
    // Like /send, the intervention message must survive the failed dispatch
    // in thread history instead of vanishing with the shifted queue entry.
    const activities = threadService.getActivities(thread.id);
    expect(activities.some((activity) => activity.kind === "message"
      && (activity.payload as { content?: string } | undefined)?.content === note)).toBe(true);

    await app.close();
    sqlite.close();
  });
  it("wakes an already-completed thread via /send when a background command finishes late", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const users = new UserService(db);
    const user = users.createUser("background-cmd-user", "secret");
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("claude-code");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      userService: users,
    });

    const headers = await authHeader(config.jwtSecret, user.id);
    const createResponse = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Claude helper", providerId: "claude-code", kind: "delegation" },
    });
    const thread = createResponse.json() as { id: string };

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "kick off a background build", titleTask: "" },
    });
    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    // The agent ends its own turn right after starting the background command,
    // so the thread flips to "completed" well before the command finishes.
    provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
    await waitFor(() => threadService.getById(thread.id)?.status === "completed");

    // The background command finishes afterwards; this is the notification
    // path backgroundCommandMonitor's completion handler drives in chat.ts.
    const resume = await interventionRunResumeRegistry.resumeThread(
      thread.id,
      "Background command finished: build succeeded.",
    );
    expect(resume).toEqual({ status: "queued" });

    await waitFor(() => provider.sendTurn.mock.calls.length >= 2);
    expect(provider.sendTurn.mock.calls[1]?.[0]).toBe("mock-session-1");
    expectThreadTurnMessage(provider.sendTurn.mock.calls[1]?.[1], "Background command finished: build succeeded.");
    expect(threadService.getById(thread.id)?.status).toBe("running");

    provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
    await waitFor(() => threadService.getById(thread.id)?.status === "completed");

    await app.close();
    sqlite.close();
  });

  it("drains persisted queued thread messages after the current turn completes", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const sessionState = new SessionStateService(db);
    const users = new UserService(db);
    const user = users.createUser("queued-thread-user", "secret");
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("codex");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      sessionState,
      userService: users,
    });

    const sessionId = "session-with-thread-queue";
    const headers = await authHeader(config.jwtSecret, user.id);
    const createResponse = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Queued thread", providerId: "codex", sessionId },
    });
    const thread = createResponse.json() as { id: string };

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "first message", titleTask: "" },
    });
    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    sessionState.set(sessionId, {
      queued_thread_messages: {
        [thread.id]: [
          {
            id: "queued-1",
            content: "second message",
            fullContent: "second message",
            displayContent: "second message",
            providerId: "codex",
            queuedAt: Date.now(),
          },
        ],
      },
    });

    provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });

    await waitFor(() => provider.sendTurn.mock.calls.length >= 2);
    expect(provider.sendTurn.mock.calls[1]?.[0]).toBe("mock-session-1");
    expectThreadTurnMessage(provider.sendTurn.mock.calls[1]?.[1], "second message");
    expect(provider.sendTurn.mock.calls[1]?.[2]).toBeUndefined();
    expect(sessionState.get(sessionId, ["queued_thread_messages"])["queued_thread_messages"]).toBeUndefined();
    expect(threadService.getActivities(thread.id).some((activity) => (
      activity.kind === "message" && activity.summary.includes("second message")
    ))).toBe(true);

    await app.close();
    sqlite.close();
  });

  it("drains a queued message with its picked provider instead of reverting to the stored one", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const sessionState = new SessionStateService(db);
    const users = new UserService(db);
    const user = users.createUser("queued-switch-user", "secret");
    const providerRegistry = new ProviderRegistry();
    const codex = new MockThreadProvider("codex");
    const claude = new MockThreadProvider("claude-code");
    providerRegistry.register(codex);
    providerRegistry.register(claude);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      sessionState,
      userService: users,
    });

    const sessionId = "session-with-queued-switch";
    const headers = await authHeader(config.jwtSecret, user.id);
    const createResponse = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Queued thread", providerId: "codex", model: "old-model", sessionId },
    });
    const thread = createResponse.json() as { id: string };

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "first message", titleTask: "" },
    });
    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => codex.sendTurn.mock.calls.length >= 1);

    sessionState.set(sessionId, {
      queued_thread_messages: {
        [thread.id]: [
          {
            id: "queued-1",
            content: "second message on the new provider",
            fullContent: "second message on the new provider",
            displayContent: "second message on the new provider",
            providerId: "claude-code",
            model: "new-model",
            queuedAt: Date.now(),
          },
        ],
      },
    });

    codex.emit({ type: "turn.completed", sessionId: "mock-session-1" });

    await waitFor(() => claude.sendTurn.mock.calls.length >= 1);
    expectThreadTurnMessage(claude.sendTurn.mock.calls[0]?.[1], "second message on the new provider");
    expect(threadService.getById(thread.id)).toMatchObject({
      providerId: "claude-code",
      model: "new-model",
    });
    expect(sessionState.get(sessionId, ["queued_thread_messages"])["queued_thread_messages"]).toBeUndefined();

    await app.close();
    sqlite.close();
  });

  it("does not reject the queued-message drain when storage fails", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const sessionState = new SessionStateService(db);
    const users = new UserService(db);
    const user = users.createUser("drain-failure-user", "secret");
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider("codex"));

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      sessionState,
      userService: users,
    });

    const sessionId = "session-drain-failure";
    const headers = await authHeader(config.jwtSecret, user.id);
    const createResponse = await app.inject({
      method: "POST",
      url: "/api/threads",
      headers,
      payload: { title: "Queued thread", providerId: "codex", sessionId },
    });
    const thread = createResponse.json() as { id: string };
    sessionState.set(sessionId, {
      queued_thread_messages: {
        [thread.id]: [{
          id: "queued-1",
          content: "second message",
          fullContent: "second message",
          displayContent: "second message",
          providerId: "codex",
          queuedAt: Date.now(),
        }],
      },
    });

    // Turn completion drains fire-and-forget (void): a storage failure must
    // be logged, not surface as an unhandled rejection.
    sqlite.close();
    const drain = (app as unknown as { drainQueuedThreadMessages: (id?: string) => Promise<void> }).drainQueuedThreadMessages;
    await expect(drain(sessionId)).resolves.toBeUndefined();

    await app.close();
  });
  it("lists threads with a bounded page and hasMore", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry: new ProviderRegistry(),
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    threadService.create({ userId: "user-1", title: "Thread 1", providerId: "codex" });
    threadService.create({ userId: "user-1", title: "Thread 2", providerId: "codex" });
    threadService.create({ userId: "user-1", title: "Thread 3", providerId: "codex" });

    const response = await app.inject({
      method: "GET",
      url: "/api/threads?limit=2",
      headers,
    });

    expect(response.statusCode).toBe(200);
    const payload = response.json() as { hasMore: boolean; threads: Array<{ title: string }> };
    expect(payload.hasMore).toBe(true);
    expect(payload.threads).toHaveLength(2);
    const titles = payload.threads.map((thread) => thread.title);
    expect(new Set(titles).size).toBe(2);
    expect(titles.every((title) => ["Thread 1", "Thread 2", "Thread 3"].includes(title))).toBe(true);

    await app.close();
    sqlite.close();
  });

  it("rejects create-pr while a thread is not completed", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const runStackedAction = vi.fn(async (): Promise<GitStepResult> => ({
      commit: { status: "skipped_no_changes" },
      push: { status: "skipped_not_requested" },
      branch: { status: "skipped_not_requested" },
      pr: { status: "skipped_not_requested" },
    }));

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry: new ProviderRegistry(),
      gitService: { runStackedAction },
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/create-pr`,
      headers,
      payload: { commitMessage: "feat: implement feature", baseBranch: "main" },
    });

    expect(response.statusCode).toBe(409);
    expect(response.json()).toEqual({
      error: "Thread must be completed before creating a pull request.",
    });
    expect(runStackedAction).not.toHaveBeenCalled();

    await app.close();
    sqlite.close();
  });

  it.each(["existing", "stale", "new"] as const)("settles a push-failure follow-up on a %s provider session", async (session) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("jait");
    providerRegistry.register(provider);
    const runStackedAction = vi.fn(async (): Promise<GitStepResult> => ({
      commit: { status: "skipped_no_changes" },
      push: { status: "failed", error: "Push rejected" },
      branch: { status: "skipped_not_requested" },
      pr: { status: "skipped_not_requested" },
    }));
    registerThreadRoutes(app, config, { threadService, providerRegistry, gitService: { runStackedAction } });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1", title: "Implement feature", providerId: "jait", workingDirectory: process.cwd(),
    });
    const completeTurn = () => provider.emit({ type: "turn.completed", sessionId: "mock-session-1" });
    if (session === "new") {
      threadService.markCompleted(thread.id);
    } else {
      const started = await app.inject({
        method: "POST", url: `/api/threads/${thread.id}/start`, headers,
        payload: { message: "Implement the feature", titleTask: "" },
      });
      expect(started.statusCode).toBe(200);
      await waitFor(() => provider.sendTurn.mock.calls.length === 1);
      completeTurn();
      await waitFor(() => threadService.getById(thread.id)?.status === "completed");
    }
    if (session === "stale") provider.sendTurn.mockRejectedValueOnce(new Error("Session closed"));
    provider.sendTurn.mockImplementationOnce(async () => { completeTurn(); });

    const response = await app.inject({
      method: "POST", url: `/api/threads/${thread.id}/create-pr`, headers, payload: {},
    });
    expect(response.statusCode, response.body).toBe(200);
    expect(response.json()).toMatchObject({ pushFailed: true, resumed: true });
    await waitFor(() => threadService.getById(thread.id)?.status === "completed");
    expect(threadService.getById(thread.id)).toMatchObject({
      status: "completed", providerSessionId: "mock-session-1", completedAt: expect.any(String), prState: null,
    });
    expect(provider.sendTurn.mock.lastCall?.at(1)).toContain("Push rejected");
    expect(provider.startSessionCalls).toHaveLength(session === "stale" ? 2 : 1);

    await app.close();
    sqlite.close();
  });

  it("creates a PR for a completed thread and updates thread metadata", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const prUrl = "https://github.com/acme/repo/pull/42";
    const runStackedAction = vi.fn(async (): Promise<GitStepResult> => ({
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
    }));

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry: new ProviderRegistry(),
      gitService: { runStackedAction },
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });
    threadService.markCompleted(thread.id);

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/create-pr`,
      headers,
      payload: { commitMessage: "feat: implement feature", baseBranch: "main" },
    });

    expect(response.statusCode).toBe(200);
    expect(response.json()).toMatchObject({
      message: `Pull request ready: ${prUrl}`,
      prUrl,
    });
    expect(runStackedAction).toHaveBeenCalledWith(
      process.cwd(),
      "commit_push_pr",
      "feat: implement feature",
      false,
      "main",
      undefined,
      undefined,
    );

    const updated = threadService.getById(thread.id);
    expect(updated?.prUrl).toBe(prUrl);
    expect(updated?.prNumber).toBe(42);
    expect(updated?.prTitle).toBe("feat: implement feature");
    expect(updated?.prBaseBranch).toBe("main");
    expect(updated?.prState).toBe("open");

    await app.close();
    sqlite.close();
  });
  
  
  it("sends follow-up messages as written, without injected PR instructions", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider();
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
      branch: "feature/existing-pr",
    });
    threadService.update(thread.id, {
      providerSessionId: "mock-session-1",
      prUrl: "https://github.com/acme/repo/pull/42",
      prState: "open",
    });

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/send`,
      headers,
      payload: { message: "Address the review feedback" },
    });

    expect(response.statusCode).toBe(200);
    // Threads are sessions: the follow-up message is sent exactly as
    // written. No PR instructions are injected into the prompt.
    expect(provider.sendTurn).toHaveBeenCalledWith(
      "mock-session-1",
      "Address the review feedback",
      undefined,
    );

    await app.close();
    sqlite.close();
  });

  it("sends restart messages as written, without injected PR instructions", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider();
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
      branch: "feature/existing-pr",
    });
    threadService.update(thread.id, {
      status: "completed",
      providerSessionId: null,
      prUrl: "https://github.com/acme/repo/pull/42",
      prState: "open",
      completedAt: new Date().toISOString(),
    });

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "Fix the failing test", titleTask: "" },
    });

    expect(response.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);
    expect(provider.sendTurn.mock.calls.some(([sessionId, content]) =>
      sessionId === "mock-session-1"
      && typeof content === "string"
      && content.includes("Fix the failing test")
      && !content.includes("existing PR"),
    )).toBe(true);
    
    await app.close();
    sqlite.close();
  });

  it.each(["expired", "expired-running", "live", "unsupported", "wrong-mode"] as const)("keeps full-access self-check permissions on a %s provider session", async state => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("jait");
    providerRegistry.register(provider);
    registerThreadRoutes(app, config, { threadService, providerRegistry });
    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.createSelfCheck({ userId: "user-1", title: "Check the release", providerId: "jait",
      workingDirectory: process.cwd(), kind: "delivery" });
    threadService.addActivity(thread.id, "message", "Ready for review", { role: "assistant", content: "Ready for review" });
    threadService.markRunning(thread.id, "pre-restart");
    if (state !== "expired-running") threadService.markCompleted(thread.id);
    provider.hasSession.mockReturnValue(state === "live");
    if (state === "unsupported") Reflect.deleteProperty(provider, "hasSession");
    if (state === "wrong-mode") {
      const start = provider.startSession.bind(provider);
      vi.spyOn(provider, "startSession").mockImplementation(options => start({ ...options, mode: "supervised" }));
    }
    try {
      const response = await app.inject({ method: "POST", url: `/api/threads/${thread.id}/send`, headers,
        payload: { message: "Verify the result", titleTask: "" } });
      if (state === "expired" || state === "expired-running") {
        expect(response.statusCode).toBe(200);
        expect(provider.startSessionCalls).toMatchObject([{ threadId: thread.id, mode: "full-access" }]);
        await waitFor(() => provider.sendTurn.mock.calls.length > 0);
        expect(provider.sendTurn).toHaveBeenCalledOnce();
        expect(provider.sendTurn.mock.calls[0]?.slice(0, 2)).toEqual(["mock-session-1", expect.stringContaining("Ready for review")]);
      } else {
        expect(response.statusCode).toBe(403);
        expect(provider.sendTurn).not.toHaveBeenCalled();
        expect(provider.startSessionCalls).toHaveLength(state === "wrong-mode" ? 1 : 0);
      }
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("replays prior thread messages when restarting with a fresh provider session", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider();
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });
    threadService.addActivity(thread.id, "message", "Investigate the flaky test", {
      role: "user",
      content: "Investigate the flaky test",
      fullContent: "Investigate the flaky test",
    });
    threadService.addActivity(thread.id, "message", "I found a race in the retry path.", {
      role: "assistant",
      content: "I found a race in the retry path.",
    });
    threadService.update(thread.id, {
      status: "completed",
      providerSessionId: null,
      completedAt: new Date().toISOString(),
    });

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "Apply the fix now", titleTask: "" },
    });

    expect(response.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);
    const firstTurn = provider.sendTurn.mock.calls[0]?.[1];
    expect(firstTurn).toEqual(expect.stringContaining("<thread-history>"));
    expect(firstTurn).toEqual(expect.stringContaining("User: Investigate the flaky test"));
    expect(firstTurn).toEqual(expect.stringContaining("Assistant: I found a race in the retry path."));
    expect(firstTurn).toEqual(expect.stringContaining("Apply the fix now"));

    await app.close();
    sqlite.close();
  });

  it("clears completedAt when resuming a thread through send", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider();
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });
    threadService.update(thread.id, {
      status: "completed",
      providerSessionId: "mock-session-1",
      completedAt: "2026-04-21T00:00:00.000Z",
    });

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/send`,
      headers,
      payload: { message: "Continue with the fix" },
    });

    expect(response.statusCode).toBe(200);
    expect(threadService.getById(thread.id)).toMatchObject({
      status: "running",
      completedAt: null,
    });

    await app.close();
    sqlite.close();
  });

  it("marks the thread PR state as creating while PR creation is in flight", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const prUrl = "https://github.com/acme/repo/pull/42";
    let resolveRun: ((result: GitStepResult) => void) | null = null;
    const runStackedAction = vi.fn(
      () =>
        new Promise<GitStepResult>((resolve) => {
          resolveRun = resolve;
        }),
    );

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry: new ProviderRegistry(),
      gitService: { runStackedAction },
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });
    threadService.markCompleted(thread.id);

    const responsePromise = app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/create-pr`,
      headers,
      payload: { commitMessage: "feat: implement feature", baseBranch: "main" },
    });

    await waitFor(() => threadService.getById(thread.id)?.prState === "creating");
    expect(threadService.getById(thread.id)?.prState).toBe("creating");

    resolveRun?.({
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
    });

    const response = await responsePromise;
    expect(response.statusCode).toBe(200);
    expect(threadService.getById(thread.id)?.prBaseBranch).toBe("main");
    expect(threadService.getById(thread.id)?.prState).toBe("open");

    await app.close();
    sqlite.close();
  });

  it("broadcasts the full thread row with running status updates", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider());
    const broadcastAll = vi.fn();
    const ws = {
      broadcastAll,
    } as unknown as WsControlPlane;

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
      ws,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Implement feature",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });
    threadService.markInterrupted(thread.id);

    const response = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
    });

    expect(response.statusCode).toBe(200);

    const statusCall = broadcastAll.mock.calls.find(
      ([event]) => (event as { type?: string }).type === "thread.status",
    );
    expect(statusCall).toBeTruthy();
    expect(statusCall?.[0]).toMatchObject({
      type: "thread.status",
      payload: {
        threadId: thread.id,
        status: "running",
        thread: expect.objectContaining({
          id: thread.id,
          status: "running",
          providerSessionId: "mock-session-1",
        }),
      },
    });

    await app.close();
    sqlite.close();
  });

  it("persists assistant text between ACP tool calls as message activities", async () => {
    // Simulates an ACP provider that emits tokens → tool.start → tool.result → tokens
    // and verifies the thread handler flushes accumulated text into message activities.
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("codex");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "ACP message test",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "do something", titleTask: "" },
    });
    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    const sid = "mock-session-1";

    // Simulate ACP event sequence: text → tool → text → done
    // Phase 1: assistant emits text tokens before a tool call
    provider.emit({ type: "token", sessionId: sid, content: "Let me " });
    provider.emit({ type: "token", sessionId: sid, content: "check that file." });

    // Phase 2: tool call starts — should flush "Let me check that file."
    provider.emit({ type: "tool.start", sessionId: sid, tool: "read_file", args: { path: "/tmp/test.txt" }, callId: "call-1" });
    provider.emit({ type: "tool.result", sessionId: sid, tool: "read_file", ok: true, message: "file contents", callId: "call-1" });

    // Phase 3: more tokens after the tool
    provider.emit({ type: "token", sessionId: sid, content: "The file contains " });
    provider.emit({ type: "token", sessionId: sid, content: "the expected data." });

    // Phase 4: turn completes — should flush "The file contains the expected data."
    provider.emit({ type: "turn.completed", sessionId: sid });

    // Wait for async processing
    await new Promise((r) => setTimeout(r, 100));

    // Verify activities (getActivities returns descending order, reverse for chronological)
    const activities = threadService.getActivities(thread.id).reverse();
    const messageActivities = activities.filter((a) => a.kind === "message");
    const toolActivities = activities.filter((a) => a.kind === "tool.start" || a.kind === "tool.result");

    // Should have at least 2 assistant message activities (one before tool, one after)
    const assistantMessages = messageActivities.filter(
      (a) => (a.payload as { role?: string })?.role === "assistant",
    );
    expect(assistantMessages.length).toBeGreaterThanOrEqual(2);

    // First assistant message: text before the tool call
    expect(assistantMessages[0]!.summary).toContain("Let me check that file.");
    const firstPayload = assistantMessages[0]!.payload as { content?: string };
    expect(firstPayload.content).toBe("Let me check that file.");

    // Second assistant message: text after the tool call
    expect(assistantMessages[1]!.summary).toContain("The file contains the expected data.");
    const secondPayload = assistantMessages[1]!.payload as { content?: string };
    expect(secondPayload.content).toBe("The file contains the expected data.");

    // Should also have tool activities
    expect(toolActivities.some((a) => a.kind === "tool.start")).toBe(true);
    expect(toolActivities.some((a) => a.kind === "tool.result")).toBe(true);

    // Verify ordering: message → tool.start → tool.result → message
    const ordered = activities.filter(
      (a) => a.kind === "message" || a.kind === "tool.start" || a.kind === "tool.result",
    );
    const kinds = ordered.map((a) => {
      if (a.kind === "message") {
        return `message:${(a.payload as { role?: string })?.role ?? "?"}`;
      }
      return a.kind;
    });

    // Expected chronological sequence: user message, assistant text, tool.start, tool.result, assistant text
    const firstAssistantIdx = kinds.indexOf("message:assistant");
    const toolStartIdx = kinds.indexOf("tool.start");
    const toolResultIdx = kinds.indexOf("tool.result");
    const lastAssistantIdx = kinds.lastIndexOf("message:assistant");

    expect(firstAssistantIdx).toBeLessThan(toolStartIdx);
    expect(toolStartIdx).toBeLessThan(toolResultIdx);
    expect(toolResultIdx).toBeLessThan(lastAssistantIdx);

    await app.close();
    sqlite.close();
  });

  it("does not lose assistant text when only tokens arrive with no tool calls", async () => {
    // Edge case: ACP provider sends tokens → turn.completed with no tools
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("codex");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Token-only test",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "explain something", titleTask: "" },
    });
    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    const sid = "mock-session-1";

    // Only tokens, no tool calls
    provider.emit({ type: "token", sessionId: sid, content: "Here is my explanation " });
    provider.emit({ type: "token", sessionId: sid, content: "of the topic." });
    provider.emit({ type: "turn.completed", sessionId: sid });

    await new Promise((r) => setTimeout(r, 100));

    const activities = threadService.getActivities(thread.id).reverse();
    const assistantMessages = activities.filter(
      (a) => a.kind === "message" && (a.payload as { role?: string })?.role === "assistant",
    );

    // The accumulated tokens should be flushed as a message activity
    expect(assistantMessages.length).toBeGreaterThanOrEqual(1);
    const payload = assistantMessages[0]!.payload as { content?: string };
    expect(payload.content).toBe("Here is my explanation of the topic.");

    await app.close();
    sqlite.close();
  });

  it("handles multiple tool calls with interleaved text", async () => {
    // Simulates: text → tool1 → text → tool2 → text → done
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("codex");
    providerRegistry.register(provider);

    registerThreadRoutes(app, config, {
      threadService,
      providerRegistry,
    });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1",
      title: "Multi-tool test",
      providerId: "codex",
      workingDirectory: process.cwd(),
    });

    const startResponse = await app.inject({
      method: "POST",
      url: `/api/threads/${thread.id}/start`,
      headers,
      payload: { message: "do multiple things", titleTask: "" },
    });
    expect(startResponse.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    const sid = "mock-session-1";

    // text1 → tool1 → text2 → tool2 → text3
    provider.emit({ type: "token", sessionId: sid, content: "First I'll read the file." });
    provider.emit({ type: "tool.start", sessionId: sid, tool: "read_file", args: { path: "/a.txt" }, callId: "c1" });
    provider.emit({ type: "tool.result", sessionId: sid, tool: "read_file", ok: true, message: "contents of a", callId: "c1" });

    provider.emit({ type: "token", sessionId: sid, content: "Now let me write the output." });
    provider.emit({ type: "tool.start", sessionId: sid, tool: "write_file", args: { path: "/b.txt" }, callId: "c2" });
    provider.emit({ type: "tool.result", sessionId: sid, tool: "write_file", ok: true, message: "written", callId: "c2" });

    provider.emit({ type: "token", sessionId: sid, content: "All done!" });
    provider.emit({ type: "turn.completed", sessionId: sid });

    await new Promise((r) => setTimeout(r, 100));

    const activities = threadService.getActivities(thread.id).reverse();
    const assistantMessages = activities.filter(
      (a) => a.kind === "message" && (a.payload as { role?: string })?.role === "assistant",
    );

    // Should have 3 assistant messages: before tool1, between tools, after tool2
    expect(assistantMessages.length).toBe(3);
    expect((assistantMessages[0]!.payload as { content: string }).content).toBe("First I'll read the file.");
    expect((assistantMessages[1]!.payload as { content: string }).content).toBe("Now let me write the output.");
    expect((assistantMessages[2]!.payload as { content: string }).content).toBe("All done!");

    await app.close();
    sqlite.close();
  });

  it("ignores Guardian telemetry, deduplicates enriched tool.start updates by callId, and allows >120 progressing calls", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new MockThreadProvider("codex");
    providerRegistry.register(provider);
    registerThreadRoutes(app, config, { threadService, providerRegistry });

    const headers = await authHeader(config.jwtSecret, "user-1");
    const thread = threadService.create({
      userId: "user-1", title: "Coordinator thread", providerId: "codex", kind: "delivery", workingDirectory: process.cwd(),
    });
    const started = await app.inject({
      method: "POST", url: `/api/threads/${thread.id}/start`, headers,
      payload: { message: "Coordinate sprint", titleTask: "" },
    });
    expect(started.statusCode).toBe(200);
    await waitFor(() => provider.sendTurn.mock.calls.length >= 1);

    const sid = "mock-session-1";
    // Emit 130 real tool calls, each preceded by a Guardian Review and two enriched tool.start updates.
    for (let i = 0; i < 130; i++) {
      provider.emit({ type: "tool.start", sessionId: sid, tool: "guardian_assessment", args: {}, callId: `guardian_assessment:${i}` });
      provider.emit({ type: "tool.result", sessionId: sid, tool: "guardian_assessment", ok: true, message: "approved", callId: `guardian_assessment:${i}` });
      provider.emit({ type: "tool.start", sessionId: sid, tool: "mcp__jait__team_chat", args: {}, callId: `call-${i}` });
      provider.emit({ type: "tool.start", sessionId: sid, tool: "mcp__jait__team_chat", args: { action: "send" }, callId: `call-${i}` });
      provider.emit({ type: "tool.result", sessionId: sid, tool: "mcp__jait__team_chat", ok: true, message: "Posted to Team.", data: { message: { id: `m-${i}` } }, callId: `call-${i}` });
    }
    provider.emit({ type: "turn.completed", sessionId: sid });
    await waitFor(() => threadService.getById(thread.id)?.status === "completed");

    const checkpoint = threadService.getExecutionCheckpoint(thread.id);
    expect(checkpoint?.calls).toBe(130);
    expect(checkpoint?.stopReason).toBeUndefined();

    await app.close();
    sqlite.close();
  });

  it("refuses starting a second concurrent thread on a managed worktree held by another running thread", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockThreadProvider("codex"));
    registerThreadRoutes(app, config, { threadService, providerRegistry });

    const { getStateDirectory } = await import("../state-directory.js");
    const { mkdirSync, rmSync } = await import("node:fs");
    const { join } = await import("node:path");
    const managedWorktree = join(getStateDirectory(), "worktrees", "test-repo", `jait-conflict-${Date.now()}`);
    mkdirSync(managedWorktree, { recursive: true });
    try {
      await app.ready();
      const headers = await authHeader(config.jwtSecret, "user-1");
      const first = threadService.create({
        userId: "user-1", title: "Writer 1", providerId: "codex", kind: "delivery", workingDirectory: managedWorktree,
      });
      const firstStart = await app.inject({
        method: "POST", url: `/api/threads/${first.id}/start`, headers,
        payload: { message: "Edit worktree first", titleTask: "" },
      });
      expect(firstStart.statusCode).toBe(200);
      const second = threadService.create({
        userId: "user-1", title: "Writer 2", providerId: "codex", kind: "delivery", workingDirectory: managedWorktree,
      });
      const response = await app.inject({
        method: "POST", url: `/api/threads/${second.id}/start`, headers,
        payload: { message: "Edit same worktree", titleTask: "" },
      });
      expect(response.statusCode).toBe(409);
      expect(response.json().error).toContain(first.id);
    } finally {
      rmSync(managedWorktree, { recursive: true, force: true });
      await app.close();
      sqlite.close();
    }
  });

  it("refuses to upgrade a legacy supervised handoff on start, send or steer", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    const app = Fastify();
    try {
      migrateDatabase(sqlite);
      const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
      const threadService = new ThreadService(db);
      const providerRegistry = new ProviderRegistry();
      const provider = new MockThreadProvider("jait");
      providerRegistry.register(provider);
      const thread = threadService.create({ userId: "user-1", title: "Legacy", providerId: "jait" });
      vi.spyOn(threadService, "handoffAuthority").mockReturnValue({
        runtimeMode: "supervised", allowedTools: null, consentSessionId: "original-chat",
      });
      registerThreadRoutes(app, config, { threadService, providerRegistry });
      const headers = await authHeader(config.jwtSecret, "user-1");
      for (const action of ["start", "send", "steer"]) {
        const response = await app.inject({
          method: "POST", url: `/api/threads/${thread.id}/${action}`, headers, payload: { message: "Continue" },
        });
        expect(response.statusCode).toBe(403);
        expect(response.json().error).toContain("Start a new assignment");
      }
      expect(provider.startSessionCalls).toHaveLength(0);
      expect(provider.sendTurn).not.toHaveBeenCalled();
    } finally {
      await app.close();
      sqlite.close();
    }
  });
});
