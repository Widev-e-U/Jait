import { UserQuestionService } from "../services/user-questions.js";
import { TeamChatService } from "../services/team-chat.js";
import { ThreadService } from "../services/threads.js";
import { personaAgentProfileSchema } from "@jait/shared";
import { EventEmitter } from "node:events";
import { describe, expect, it, vi } from "vitest";
import { backgroundCommandMonitor } from "../services/background-command-monitor.js";
import { AuditWriter } from "../services/audit.js";
import { createServer } from "../server.js";
import { loadConfig } from "../config.js";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { messages } from "../db/schema.js";
import type { CliProviderAdapter, ProviderEvent, ProviderInfo, ProviderSession, StartSessionOptions } from "../providers/contracts.js";
import { ProviderUsageService } from "../services/provider-usage.js";
import { ProviderRegistry } from "../providers/registry.js";
import { signAuthToken } from "../security/http-auth.js";
import { ChatLoopService } from "../services/chat-loops.js";
import { ProjectService } from "../services/projects.js";
import { SurfaceRegistry } from "../surfaces/registry.js";
import { createToolRegistry } from "../tools/index.js";
import type { MobilePushService } from "../services/mobile-push.js";
import { SessionService } from "../services/sessions.js";
import { SessionStateService } from "../services/session-state.js";
import { UserService } from "../services/users.js";
import { getMcpSessionActivity } from "./mcp-server.js";
import {
  canUseGatewayProviderForProject,
  resolveChatProviderNode,
  buildCliProviderSystemPrompt,
  getExternalFileMutationPath,
  getProviderRequestErrorMessage,
  isNonRecoverableProviderRequestError,
  normalizeProviderSessionError,
} from "./chat.js";

describe("buildCliProviderSystemPrompt", () => {
  it("keeps Jait routing and user context without duplicating the full internal agent manual", () => {
    const prompt = buildCliProviderSystemPrompt("codex", "gpt-5.4", "agent", {
      projectRoot: "/work/project",
      architectureGraph: "graph TD; A-->B".repeat(500),
      projectInstructions: "Use the repository conventions.",
      skills: [{
        id: "debugging",
        name: "Debugging",
        description: "Use for root-cause analysis.",
        filePath: "/skills/debugging/SKILL.md",
        source: "bundled",
        enabled: true,
      }],
    });

    expect(prompt).toContain("always use `jait.terminal`");
    expect(prompt).toContain("Do not introduce yourself by name unless the user asks");
    expect(prompt).toContain("/work/project");
    // Skills are lazy-discovered now: the prompt carries the discovery
    // instruction, not the skill's file path.
    expect(prompt).toContain("<skillDiscovery>");
    expect(prompt).not.toContain("/skills/debugging/SKILL.md");
    expect(prompt).toContain("Use the repository conventions.");
    expect(prompt).not.toContain("graph TD");
    expect(prompt).not.toContain("## Preambles and progress updates");
    expect(prompt.length).toBeLessThan(12_000);
    expect(prompt).toContain("tools_execute");
    expect(prompt).not.toContain("<providerToolCalling>");
  });

  it("teaches OpenCode models to reach Jait tools through Code Mode execute/search", () => {
    const prompt = buildCliProviderSystemPrompt("opencode", "opencode-go/muse-ember-1.1-free", "agent", {});
    expect(prompt).toContain("<providerToolCalling>");
    expect(prompt).toContain("`execute` Code Mode");
    expect(prompt).toContain("search({ query:");
    expect(prompt).toContain("`jait.terminal` → `tools.jait_core.jait_terminal`");
    expect(prompt).toContain("tools.jait_core.jait_catalog");
    expect(prompt).toContain("tools.jait_core.user_ask");
    // The canonical instruction stays; the section maps it to the real path.
    expect(prompt).toContain("always use `jait.terminal`");
    expect(prompt).toContain("Never use this provider's native shell, read, edit, write, grep, glob, list, or question tools");
  });

  it("covers both MCP calling conventions for unclassified future providers", () => {
    const prompt = buildCliProviderSystemPrompt("some-future-provider", undefined, "agent", {});
    expect(prompt).toContain("<providerToolCalling>");
    expect(prompt).toContain("mcp__jait_core__jait_terminal");
    expect(prompt).toContain("tools.jait_core.jait_terminal");
    expect(prompt).toContain("search({ query:");
  });
});

describe("canUseGatewayProviderForProject", () => {
  it("does not allow gateway CLI profiles in a remote project", () => {
    expect(canUseGatewayProviderForProject("desktop-windows-node")).toBe(false);
    expect(canUseGatewayProviderForProject("gateway")).toBe(true);
    expect(canUseGatewayProviderForProject(null)).toBe(true);
  });
});

describe("resolveChatProviderNode", () => {
  it("keeps project and explicitly selected personal devices ahead of incidental remote surfaces", () => {
    expect(resolveChatProviderNode("gateway", undefined)).toBe("gateway");
    expect(resolveChatProviderNode("linux-node", undefined)).toBe("linux-node");
    expect(resolveChatProviderNode(undefined, "gateway")).toBe("gateway");
    expect(resolveChatProviderNode(undefined, "linux-node")).toBe("linux-node");
  });

  it("keeps a chat without an owner on the gateway (no drift to a remote surface node)", () => {
    expect(resolveChatProviderNode(undefined, undefined)).toBe("gateway");
    expect(resolveChatProviderNode("", "  ")).toBe("gateway");
  });
});

describe("getExternalFileMutationPath", () => {
  it("recognizes edit-style tool names used by external providers", () => {
    expect(getExternalFileMutationPath("edit", { path: "/tmp/a.ts" })).toBe("/tmp/a.ts");
    expect(getExternalFileMutationPath("file.write", { filePath: "/tmp/b.ts" })).toBe("/tmp/b.ts");
    expect(getExternalFileMutationPath("write", { file_path: "/tmp/c.ts" })).toBe("/tmp/c.ts");
    expect(getExternalFileMutationPath("create_file", { filename: "/tmp/d.ts" })).toBe("/tmp/d.ts");
    expect(getExternalFileMutationPath("replace_string_in_file", { targetFile: "/tmp/e.ts" })).toBe("/tmp/e.ts");
    expect(getExternalFileMutationPath("edit", { relative_path: "src/f.ts" })).toBe("src/f.ts");
    expect(getExternalFileMutationPath("edit", { changes: [{ path: "src/g.ts" }] })).toBe("src/g.ts");
    expect(getExternalFileMutationPath("edit", { input: { changes: [{ file_path: "src/h.ts" }] } })).toBe("src/h.ts");
  });

  it("ignores non-mutating tools", () => {
    expect(getExternalFileMutationPath("read", { path: "/tmp/a.ts" })).toBeNull();
    expect(getExternalFileMutationPath("web", { path: "/tmp/a.ts" })).toBeNull();
    expect(getExternalFileMutationPath("execute", { command: "echo hi" })).toBeNull();
  });
});

describe("normalizeProviderSessionError", () => {
  it("preserves the reset time of an Antigravity quota error", () => {
    const error = "Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 2h22m25s.";
    expect(normalizeProviderSessionError(error)).toBe(error);
  });

  it("keeps auth and provider limit errors stable as authentication required", () => {
    expect(normalizeProviderSessionError("Usage limit reached for this provider")).toBe("Authentication required");
    expect(normalizeProviderSessionError("Please log in before continuing")).toBe("Authentication required");
    expect(normalizeProviderSessionError("Temporary provider outage")).toBe("Temporary provider outage");
  });

  it("extracts actionable ACP details and distinguishes non-recoverable limits", () => {
    const error = Object.assign(new Error("Internal error"), {
      code: -32603,
      data: {
        message: "Your workspace is out of credits. Ask your workspace owner to refill in order to continue.",
        codexErrorInfo: "usageLimitExceeded",
      },
    });

    expect(getProviderRequestErrorMessage(error)).toContain("out of credits");
    expect(isNonRecoverableProviderRequestError(error)).toBe(true);
    expect(isNonRecoverableProviderRequestError(new Error("Session process exited"))).toBe(false);
  });
});

const testConfig = {
  ...loadConfig(),
  port: 0,
  wsPort: 0,
  logLevel: "silent",
  nodeEnv: "test",
};

async function authHeaders() {
  const token = await signAuthToken({ id: "chat-provider-user", username: "tester" }, testConfig.jwtSecret);
  return { authorization: `Bearer ${token}` };
}

class MockChatProvider implements CliProviderAdapter {
  readonly id = "codex" as const;
  readonly info: ProviderInfo = {
    id: "codex",
    name: "Mock Codex",
    description: "Test provider",
    available: true,
    modes: ["full-access", "supervised"],
  };

  readonly startSession = vi.fn(async (options: StartSessionOptions): Promise<ProviderSession> => {
    const sessionId = `mock-session-${this.startSession.mock.calls.length}`;
    this.emit({ type: "session.started", sessionId });
    return {
      id: sessionId,
      providerId: this.id,
      threadId: options.threadId,
      status: "running",
      runtimeMode: options.mode,
      startedAt: new Date().toISOString(),
    };
  });

  readonly sendTurn = vi.fn(async (sessionId: string, _content?: string, _attachments?: unknown[]): Promise<void> => {
    setTimeout(() => {
      this.emit({ type: "token", sessionId, content: "ok" });
      this.emit({ type: "turn.completed", sessionId });
    }, 0);
  });

  readonly stopSession = vi.fn(async (): Promise<void> => {});

  private emitter = new EventEmitter();

  async checkAvailability(): Promise<boolean> {
    return true;
  }

  readonly interruptTurn = vi.fn(async (): Promise<void> => {});

  async respondToApproval(): Promise<void> {
    return;
  }

  onEvent(handler: (event: ProviderEvent) => void): () => void {
    this.emitter.on("event", handler);
    return () => this.emitter.off("event", handler);
  }

  listenerCountForTest(): number {
    return this.emitter.listenerCount("event");
  }

  emitForTest(event: ProviderEvent): void {
    this.emitter.emit("event", event);
  }

  private emit(event: ProviderEvent): void {
    this.emitForTest(event);
  }
}

class MockOpenCodeChatProvider extends MockChatProvider {
  override readonly id = "opencode" as const;
  override readonly providerType = "opencode" as const;
  override readonly info: ProviderInfo = {
    id: "opencode",
    providerType: "opencode",
    name: "Mock OpenCode",
    description: "Test provider",
    available: true,
    modes: ["full-access", "supervised"],
  };
}

class MockCreditErrorChatProvider extends MockChatProvider {
  override readonly sendTurn = vi.fn(async (): Promise<void> => {
    throw Object.assign(new Error("Internal error"), {
      code: -32603,
      data: {
        message: "Your workspace is out of credits. Ask your workspace owner to refill in order to continue.",
        codexErrorInfo: "usageLimitExceeded",
      },
    });
  });
}

class MockTodoChatProvider extends MockChatProvider {
  override readonly sendTurn = vi.fn(async (sessionId: string, _content?: string): Promise<void> => {
    setTimeout(() => {
      this.emitForTest({
        type: "tool.start",
        sessionId,
        callId: "todo-call-1",
        tool: "todo",
        args: {
          todoList: [
            { id: 1, title: "Trace bug", status: "in-progress" },
            { id: 2, title: "Patch bug", status: "not-started" },
          ],
        },
      });
      this.emitForTest({
        type: "tool.result",
        sessionId,
        callId: "todo-call-1",
        tool: "todo",
        ok: true,
        message: "Todo list updated (0/2 done). Working on: Trace bug",
        data: {
          items: [
            { id: 1, title: "Trace bug", status: "in-progress" },
            { id: 2, title: "Patch bug", status: "not-started" },
          ],
        },
      });
      this.emitForTest({ type: "turn.completed", sessionId });
    }, 0);
  });
}

class MockCancelledChatProvider extends MockChatProvider {
  partialEmitted = false;

  override readonly sendTurn = vi.fn(async (sessionId: string, _content?: string): Promise<void> => {
    setTimeout(() => {
      this.partialEmitted = true;
      this.emitForTest({ type: "token", sessionId, content: "Partial answer before cancellation." });
    }, 0);
  });

  override readonly interruptTurn = vi.fn(async (sessionId: string): Promise<void> => {
    this.emitForTest({ type: "session.error", sessionId, error: "Turn cancelled" });
  });
}

class MockHangingSendTurnChatProvider extends MockChatProvider {
  private releaseSendTurn: (() => void) | null = null;

  override readonly sendTurn = vi.fn(async (): Promise<void> => new Promise<void>((resolve) => {
    this.releaseSendTurn = resolve;
  }));

  release(): void {
    this.releaseSendTurn?.();
    this.releaseSendTurn = null;
  }
}

class MockHangingFirstTurnChatProvider extends MockChatProvider {
  override readonly sendTurn = vi.fn(async (sessionId: string): Promise<void> => {
    if (this.sendTurn.mock.calls.length === 1) {
      return new Promise<void>(() => {});
    }
    setTimeout(() => {
      this.emitForTest({ type: "token", sessionId, content: "restarted" });
      this.emitForTest({ type: "turn.completed", sessionId });
    }, 0);
  });
}

class MockInterleavedToolChatProvider extends MockChatProvider {
  override readonly sendTurn = vi.fn(async (sessionId: string, _content?: string): Promise<void> => {
    setTimeout(() => {
      this.emitForTest({ type: "token", sessionId, content: "Before tool.\n" });
      this.emitForTest({
        type: "tool.start",
        sessionId,
        callId: "tool-call-1",
        tool: "read",
        args: { path: "src/example.ts" },
      });
      this.emitForTest({
        type: "tool.result",
        sessionId,
        callId: "tool-call-1",
        tool: "read",
        ok: true,
        message: "Read src/example.ts",
        data: { output: "example" },
      });
      this.emitForTest({ type: "token", sessionId, content: "\nAfter tool." });
      this.emitForTest({ type: "turn.completed", sessionId });
    }, 0);
  });
}

class MockSilentChatProvider extends MockChatProvider {
  override readonly sendTurn = vi.fn(async (sessionId: string): Promise<void> => {
    setTimeout(() => {
      this.emitForTest({ type: "token", sessionId, content: "finished after silent reasoning" });
      this.emitForTest({ type: "turn.completed", sessionId });
    }, 400);
  });
}

class MockApprovalChatProvider extends MockChatProvider {
  approvalEmitted = false;

  override readonly sendTurn = vi.fn(async (sessionId: string, _content?: string): Promise<void> => {
    setTimeout(() => {
      this.approvalEmitted = true;
      this.emitForTest({
        type: "tool.approval-required",
        sessionId,
        tool: "edit",
        args: { path: "src/needs-approval.ts" },
        requestId: "approval-request-1",
      });
    }, 0);
  });

  override readonly respondToApproval = vi.fn(async (sessionId: string, requestId: string, approved: boolean): Promise<void> => {
    this.emitForTest({
      type: "tool.result",
      sessionId,
      callId: "edit-call-1",
      tool: "edit",
      ok: approved,
      message: approved ? "Approved" : "Rejected",
      data: { requestId },
    });
    this.emitForTest({ type: "token", sessionId, content: approved ? "Approved and continuing." : "Rejected." });
    this.emitForTest({ type: "turn.completed", sessionId });
  });
}

async function waitForAssertion(assertion: () => void, timeoutMs = 1000): Promise<void> {
  const startedAt = Date.now();
  let lastError: unknown;
  while (Date.now() - startedAt < timeoutMs) {
    try {
      assertion();
      return;
    } catch (error) {
      lastError = error;
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  }
  throw lastError;
}

describe("chat external provider runtime mode selection", () => {
  it("does not reuse a cached CLI after the authenticated session owner changes", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const first = userService.createUser("first-cli-user", "password123");
    const second = userService.createUser("second-cli-user", "password123");
    const session = sessionService.create({ userId: first.id });
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { db, sqlite, sessionService, sessionState, userService, providerRegistry });
    const firstToken = await signAuthToken({ id: first.id, username: first.username }, testConfig.jwtSecret);
    const secondToken = await signAuthToken({ id: second.id, username: second.username }, testConfig.jwtSecret);
    try {
      const send = (token: string, content: string) => app.inject({ method: "POST", url: "/api/chat",
        headers: { authorization: `Bearer ${token}` }, payload: { sessionId: session.id, content, provider: "codex" } });
      expect((await send(firstToken, "First")).statusCode).toBe(200);
      sqlite.prepare("UPDATE sessions SET user_id = ? WHERE id = ?").run(second.id, session.id);
      expect((await send(secondToken, "Second")).statusCode).toBe(200);
      expect(provider.stopSession).toHaveBeenCalledTimes(1);
      expect(provider.startSession).toHaveBeenCalledTimes(2);
      expect(provider.sendTurn.mock.calls[0]?.[0]).not.toBe(provider.sendTurn.mock.calls[1]?.[0]);
    } finally { await app.close(); sqlite.close(); }
  });
  it("resolves Auto past an exhausted account while keeping the chat on Auto", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("auto-owner", "password123");
    const session = sessionService.create({ userId: user.id });
    sessionState.set(session.id, { "chat.provider": "auto" });
    const providerRegistry = new ProviderRegistry();
    const provider = new MockChatProvider();
    providerRegistry.register(Object.assign(provider, { listModels: async () => [{ id: "chat-model", name: "Chat model" }] }));
    const exhausted = Object.assign(new MockChatProvider(), {
      id: "exhausted-codex", ownerUserId: user.id, listModels: async () => [{ id: "blocked-model", name: "Blocked model" }],
    });
    providerRegistry.register(exhausted);
    const providerUsageService = new ProviderUsageService(db);
    providerUsageService.recordClaudeRateLimit(exhausted.id, "claude-code", {
      status: "rejected", utilization: 1, rateLimitType: "five_hour", resetsAt: Math.floor(Date.now() / 1000) + 60,
    });
    const app = await createServer(testConfig, { db, sqlite, sessionService, sessionState, userService, providerRegistry, providerUsageService });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    try {
      const send = () => app.inject({ method: "POST", url: "/api/chat", headers: { authorization: `Bearer ${token}` },
        payload: { sessionId: session.id, content: "Check my code", provider: "auto", model: "ignored" } });
      expect((await send()).statusCode).toBe(400);
      expect(provider.startSession).not.toHaveBeenCalled();
      userService.updateSettings(user.id, { apiKeys: { JEV_API_KEY: "test-auto" } });
      const response = await send();
      expect(response.statusCode).toBe(200);
      expect(exhausted.startSession).not.toHaveBeenCalled();
      expect(response.body).toContain('"autoProviderLabel":"Mock Codex"');
      const history = await app.inject({ method: "GET", url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` } });
      expect(history.json().autoProviderLabel).toBe("Mock Codex");
      expect(provider.startSession.mock.calls[0]?.[0].model).toBe("chat-model");
      expect(sessionState.get(session.id, ["chat.provider"])["chat.provider"]).toBe("auto");
    } finally { await app.close(); sqlite.close(); }
  });

  it("restarts a cached CLI when the selected provider adapter changes", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("adapter-owner", "password123");
    const session = sessionService.create({ userId: user.id });
    const providerRegistry = new ProviderRegistry();
    const oldProvider = new MockChatProvider();
    const newProvider = new MockChatProvider();
    providerRegistry.register(oldProvider);
    const app = await createServer(testConfig, { db, sqlite, sessionService, sessionState, userService, providerRegistry });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    try {
      const send = (content: string) => app.inject({ method: "POST", url: "/api/chat", headers,
        payload: { sessionId: session.id, content, provider: "codex" } });
      expect((await send("First")).statusCode).toBe(200);
      providerRegistry.register(newProvider);
      expect((await send("Second")).statusCode).toBe(200);
      expect(oldProvider.stopSession).toHaveBeenCalled();
      expect(oldProvider.sendTurn).toHaveBeenCalledTimes(1);
      expect(newProvider.startSession).toHaveBeenCalledTimes(1);
      expect(newProvider.sendTurn).toHaveBeenCalledTimes(1);
    } finally { await app.close(); sqlite.close(); }
  });
  it("attributes a user message to the authenticated account, ignoring a claimed author", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("message-author", "password123");
    const session = sessionService.create({ userId: user.id });
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockChatProvider());
    const app = await createServer(testConfig, { db, sqlite, sessionService, sessionState, userService, providerRegistry });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    try {
      const response = await app.inject({ method: "POST", url: "/api/chat", headers,
        payload: { sessionId: session.id, content: "Hello", provider: "codex", authorUserId: "forged" } });
      expect(response.statusCode).toBe(200);
      const row = sqlite.prepare("SELECT author_user_id FROM messages WHERE session_id = ? AND role = 'user'").get(session.id) as { author_user_id: string };
      expect(row.author_user_id).toBe(user.id);
      const snapshot = await app.inject({ method: "GET", url: `/api/sessions/${session.id}/messages`, headers });
      expect(snapshot.statusCode).toBe(200);
      expect(snapshot.json().messages.find((message: { role: string }) => message.role === "user").authorUserId).toBe(user.id);
    } finally { await app.close(); sqlite.close(); }
  });
  it.each(["error", "paused"] as const)("refreshes a %s goal in reused CLI sessions", async (status) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("goal-owner", "password123");
    const session = sessionService.create({ userId: user.id, name: "Saved goal" });
    const chatLoops = new ChatLoopService(sessionService);
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { db, sqlite, sessionService, sessionState, userService, providerRegistry, chatLoops });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const send = (content: string) => app.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content, provider: "codex", runtimeMode: "full-access" } });
    try {
      expect((await send("Inspect current work")).statusCode).toBe(200);
      chatLoops.goal(session.id, "Finish saved migration", ["All components verified"]);
      if (status === "error") chatLoops.finishTurn(session.id, "Workspace is out of credits");
      else chatLoops.control(session.id, "pause");
      expect((await send("Why did the goal stop?")).statusCode).toBe(200);
      expect(provider.startSession).toHaveBeenCalledOnce();
      expect(provider.sendTurn).toHaveBeenCalledTimes(2);
      const prompt = provider.sendTurn.mock.calls[1]![1];
      expect(prompt).toContain("<chatGoalLoop>");
      expect(prompt).toContain(`Loop status: ${status}`);
      expect(prompt).toContain("Finish saved migration");
      expect(prompt).toContain("loop.resume before working on it");
      if (status === "error") expect(prompt).toContain("Workspace is out of credits");
      // Asking about the failure grants no automatic resume authority.
      expect(chatLoops.get(session.id)?.status).toBe(status);
    } finally { await app.close(); sqlite.close(); }
  });

  it.each([false, true])("delivers uploaded images on first and reused turns, including display-segment uploads (recovery=%s)", async (recovery) => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const image = { name: "colleague.png", mimeType: "image/png", data: "aGVsbG8=" };
    const document = { name: "notes.txt", mimeType: "text/plain", data: Buffer.from("colleague notes").toString("base64") };
    try {
      const headers = await authHeaders();
      for (const payload of [
        { content: "help me fix it", attachments: [image, document], displaySegments: [{ type: "image", ...image }] },
        { content: "", displaySegments: [{ type: "image", ...image }] },
      ]) {
        if (recovery && provider.sendTurn.mock.calls.length > 0) {
          provider.sendTurn.mockRejectedValueOnce(new Error("Session process exited"));
        }
        const response = await app.inject({
          method: "POST", url: "/api/chat", headers,
          payload: { ...payload, sessionId: `uploaded-images-session-${recovery}`, provider: "codex" },
        });
        expect(response.body).toContain('"type":"done"');
      }
      expect(provider.startSession).toHaveBeenCalledTimes(recovery ? 2 : 1);
      expect(provider.sendTurn).toHaveBeenCalledTimes(recovery ? 3 : 2);
      for (const call of provider.sendTurn.mock.calls) expect(call[2]).toEqual([image]);
      expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("colleague notes");
      expect(provider.sendTurn.mock.calls[0]?.[1]).not.toContain(image.data);
    } finally {
      await app.close();
    }
  });

  it("lets a CLI provider read the end of an upload kept out of its prompt", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const projectService = new ProjectService(db);
    const surfaceRegistry = new SurfaceRegistry();
    const toolRegistry = createToolRegistry(surfaceRegistry, { chatAttachmentDatabase: sqlite, projectService });
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { db, sqlite, sessionService, projectService, toolRegistry, providerRegistry });
    const session = sessionService.create({ userId: "chat-provider-user" });
    const tail = "2026-12-31;7.25";
    const source = "date;kWh\n" + "2026-01-01;0.0\n".repeat(65_000) + tail;
    try {
      const response = await app.inject({ method: "POST", url: "/api/chat", headers: await authHeaders(), payload: {
        sessionId: session.id, provider: "codex", content: "Analyze my export",
        attachments: [{ name: "meter.csv", mimeType: "text/csv", data: Buffer.from(source).toString("base64") }],
      } });
      expect(response.body).toContain('"type":"done"');
      const prompt = provider.sendTurn.mock.calls[0]?.[1];
      expect(prompt).toContain("chat.attachment.read");
      expect(prompt).not.toContain(tail);
      expect(prompt).not.toContain("[truncated]");
      const ref = provider.startSession.mock.calls[0]![0].mcpServers!.find(server => server.name === "jait")!;
      const url = new URL(ref.url!);
      const call = async (name: string, args = {}) => {
        const result = (await app.inject({ method: "POST", url: url.pathname + url.search, headers: ref.headers,
          payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
        })).json().result;
        expect(result.isError).toBe(false);
        return JSON.parse(result.content[0].text).data;
      };
      const { attachments } = await call("chat_attachment_list");
      expect(attachments).toHaveLength(1);
      const { messageId, index } = attachments[0];
      expect(await call("chat_attachment_read", { messageId, index, query: "2026-12-31" })).toMatchObject({
        content: tail, nextOffset: null, size: source.length,
      });
    } finally { await app.close(); sqlite.close(); }
  });

  it("runs Codex without an API key for the configured OpenCode Go backend", async () => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer({ ...testConfig, llmProvider: "opencode-go", openaiApiKey: "" }, { providerRegistry });
    try {
      const response = await app.inject({
        method: "POST",
        url: "/api/chat",
        headers: await authHeaders(),
        payload: { content: "hello", sessionId: "codex-without-go-key", provider: "codex", runtimeMode: "full-access" },
      });
      expect(response.statusCode).toBe(200);
      expect(response.body).toContain('"type":"done"');
      expect(provider.sendTurn).toHaveBeenCalledOnce();
    } finally {
      await app.close();
    }
  });

  it.each(["regular chat", "direct agent chat", "failed chat"])("sends CLI completion alerts for user chats (%s)", async (chatKind) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const threadService = new ThreadService(db);
    const user = userService.createUser("notification-owner", "password123");
    const teamChat = new TeamChatService(db, sessionService, threadService);
    threadService.savePersonaAgent(user.id, personaAgentProfileSchema.parse({
      id: "agent", name: "James", persona: "Check the connection.", avatar: "Nova",
      providerId: "codex", model: "codex-model", paused: false, allowedTools: [],
      repositoryIds: [], skillIds: [], schedule: { kind: "adaptive", rules: "" },
      notificationChannels: [], notificationEvents: [],
    }));
    const directAgent = chatKind === "direct agent chat";
    const session = directAgent ? teamChat.openProfileChat(user.id, "agent")!
      : sessionService.create({ userId: user.id, name: chatKind });
    const provider = chatKind === "regular chat" ? new MockInterleavedToolChatProvider() : new MockChatProvider();
    if (chatKind !== "regular chat") provider.sendTurn.mockImplementation(async (sessionId) => {
      if (chatKind === "failed chat") throw new Error("Private provider failure");
      provider.emitForTest({ type: "token", sessionId, content: sessionId === "mock-session-1" ? "Connection worked" : "Checked the connection" });
      provider.emitForTest({ type: "turn.completed", sessionId });
    });
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const sendChatCompleted = vi.fn().mockResolvedValue(undefined);
    const app = await createServer(testConfig, {
      db, sqlite, userService, sessionService, threadService, teamChat, providerRegistry,
      mobilePush: { sendChatCompleted } as unknown as MobilePushService,
    });
    const completion = vi.spyOn(globalThis, "fetch");
    try {
      const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
      const response = await app.inject({
        method: "POST", url: "/api/chat", headers: { authorization: `Bearer ${token}` },
        payload: { content: "Check the connection", sessionId: session.id, provider: "codex", model: "codex-model" },
      });
      expect(response.statusCode).toBe(200);
      if (!directAgent) {
        const failed = chatKind === "failed chat";
        await vi.waitFor(() => expect(sendChatCompleted).toHaveBeenCalledOnce());
        expect(sendChatCompleted).toHaveBeenCalledWith(user.id, expect.objectContaining({
          kind: "completion", sessionId: session.id, includeToast: true,
          level: failed ? "error" : "success",
          body: failed ? "Open the chat to review the error." : "After tool.",
          link: `/chat?sessionId=${session.id}`,
        }));
        if (!failed) expect(provider.startSession).toHaveBeenCalledOnce();
        expect(JSON.stringify(sendChatCompleted.mock.calls)).not.toContain("Private provider failure");
        return;
      }
      expect(response.body).toContain("Connection worked");
      await vi.waitFor(() => expect(sendChatCompleted).toHaveBeenCalledOnce());
      expect(sendChatCompleted).toHaveBeenCalledWith(user.id, expect.objectContaining({
        kind: "completion", includeToast: true, title: "Checked the connection", body: "", sessionId: session.id,
      }));
      expect(sendChatCompleted.mock.calls[0]?.[1].agentName).toBe(directAgent ? "James" : undefined);
      expect(response.body).not.toContain("Checked the connection");
      expect(provider.startSession).toHaveBeenNthCalledWith(2, expect.objectContaining({
        model: "codex-model", mode: "supervised", mcpServers: [],
      }));
      expect(provider.sendTurn).toHaveBeenNthCalledWith(2, "mock-session-2", expect.stringContaining("Assistant response:\nConnection worked"));
      expect(provider.stopSession).toHaveBeenCalledWith("mock-session-2");
      expect(completion).not.toHaveBeenCalled();
    } finally {
      completion.mockRestore();
      await app.close();
      teamChat.close();
      sqlite.close();
    }
  });

  it.each(["user.ask", "browser.handoff"])("resumes an idle CLI after a delayed %s answer through HTTP", async (requestedBy) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("question-owner", "password123");
    const session = sessionService.create({ userId: user.id, name: "Browser handoff" });
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const questions = new UserQuestionService();
    const app = await createServer(testConfig, { db, sqlite, sessionService, sessionState, userService,
      providerRegistry, userQuestionService: questions });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    try {
      await app.inject({ method: "POST", url: "/api/chat", headers,
        payload: { sessionId: session.id, content: "Continue after my answer", provider: "codex", runtimeMode: "full-access" } });
      vi.useFakeTimers();
      const id = questions.startResumable({ sessionId: session.id, userId: user.id, requestedBy,
        questions: [{ id: "browser", header: "Browser", question: "Finish this step" }] });
      const wait = questions.waitForAnswer(id, session.id, user.id);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(await wait).toEqual({ status: "pending" });
      vi.useRealTimers();
      expect(provider.sendTurn).toHaveBeenCalledTimes(1);
      const submitted = await app.inject({ method: "POST", url: `/api/user-questions/requests/${id}/submit`, headers,
        payload: { answers: { browser: { selected: ["Done"], freeText: null, skipped: false } } } });
      expect(submitted.statusCode).toBe(200);
      await vi.waitFor(() => expect(provider.sendTurn).toHaveBeenCalledTimes(2));
      expect(provider.sendTurn.mock.calls[1]![1]).toContain(`${requestedBy} with only requestId=`);
      expect(provider.startSession.mock.calls.at(-1)![0].mode).toBe("full-access");
      const history = await app.inject({ method: "GET", url: `/api/sessions/${session.id}/messages`, headers });
      expect(history.body).not.toContain("Call browser.handoff with only requestId=");
    } finally {
      vi.useRealTimers();
      await app.close();
      sqlite.close();
    }
  });

  it("delivers background completions to an active CLI without exposing internal steering", async () => {
    const sessionId = "cli-hidden-background-completion";
    const monitorSpy = vi.spyOn(backgroundCommandMonitor, "setCompletionHandler");
    let completeCommand: () => Promise<void> = async () => {};
    class BackgroundProvider extends MockChatProvider {
      override readonly sendTurn = vi.fn(async (providerSessionId: string, _content?: string): Promise<void> => {
        if (this.sendTurn.mock.calls.length === 1) await completeCommand();
        setTimeout(() => {
          this.emitForTest({ type: "token", sessionId: providerSessionId, content: "verified" });
          this.emitForTest({ type: "turn.completed", sessionId: providerSessionId });
        }, 0);
      });
    }
    const provider = new BackgroundProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const handler = monitorSpy.mock.calls.at(-1)![0];
    completeCommand = async () => { await handler({
      sessionId, terminalId: "tty-hidden", command: "check-private-output", exitCode: 0,
      output: "private completion evidence", durationMs: 1000,
    }); };
    try {
      const headers = await authHeaders();
      const response = await app.inject({
        method: "POST", url: "/api/chat", headers,
        payload: { content: "verify", sessionId, provider: "codex", runtimeMode: "full-access" },
      });
      expect(response.statusCode).toBe(200);
      expect(provider.sendTurn).toHaveBeenCalledTimes(2);
      expect(provider.sendTurn.mock.calls[1]?.[1]).toContain("private completion evidence");
      expect(response.body).toContain('"type":"done"');
      expect(response.body).not.toContain('"type":"steering"');
      expect(response.body).not.toContain("private completion evidence");
      expect(response.body).not.toContain("[system-notification:");
      const history = await app.inject({ method: "GET", url: `/api/sessions/${sessionId}/messages`, headers });
      expect(history.statusCode).toBe(200);
      expect(history.body).not.toContain("private completion evidence");
      expect(history.body).not.toContain('"type":"steering"');
    } finally {
      monitorSpy.mockRestore();
      await app.close();
    }
  });

  it("allows a silent CLI turn to finish without interrupting it", { timeout: 30_000 }, async () => {
    expect(loadConfig()).not.toHaveProperty("cliTurnTimeoutMs");

    const provider = new MockSilentChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "think carefully",
        sessionId: "chat-silent-turn-session",
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);
    expect(response.body).toContain("finished after silent reasoning");
    expect(response.body).toContain('"type":"done"');
    expect(provider.interruptTurn).not.toHaveBeenCalled();

    await app.close();
  });

  it("streams actionable provider limit errors without retrying a fresh session", { timeout: 30_000 }, async () => {
    const provider = new MockCreditErrorChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "continue the task",
        sessionId: "chat-provider-credit-error-session",
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);
    expect(response.body).toContain("Your workspace is out of credits");
    expect(response.body).not.toContain('"type":"done"');
    expect(response.body).not.toContain('"message":"Internal error"');
    expect(provider.startSession).toHaveBeenCalledTimes(1);
    expect(provider.sendTurn).toHaveBeenCalledTimes(1);

    await app.close();
  });

  it("passes the requested runtime mode to the provider and restarts when the mode changes", { timeout: 30_000 }, async () => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();

    const supervised = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "hello",
        sessionId: "chat-runtime-mode-session",
        provider: "codex",
        runtimeMode: "supervised",
      },
    });

    expect(supervised.statusCode).toBe(200);
    expect(provider.startSession).toHaveBeenCalledTimes(1);
    expect(provider.startSession.mock.calls[0]?.[0]).toMatchObject({ mode: "supervised" });
    expect(provider.stopSession).not.toHaveBeenCalled();

    const fullAccess = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "hello again",
        sessionId: "chat-runtime-mode-session",
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(fullAccess.statusCode).toBe(200);
    expect(provider.stopSession).toHaveBeenCalledTimes(1);
    expect(provider.startSession).toHaveBeenCalledTimes(2);
    expect(provider.startSession.mock.calls[1]?.[0]).toMatchObject({ mode: "full-access" });

    await app.close();
  });

  it("restarts the provider session when the selected model or reasoning effort changes", { timeout: 30_000 }, async () => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();
    const sessionId = "chat-model-effort-session";

    await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "first turn",
        sessionId,
        provider: "codex",
        runtimeMode: "full-access",
        model: "gpt-5.6-sol",
        reasoningEffort: "high",
      },
    });

    await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "second turn",
        sessionId,
        provider: "codex",
        runtimeMode: "full-access",
        model: "gpt-5.6-terra",
        reasoningEffort: "ultra",
      },
    });

    expect(provider.stopSession).toHaveBeenCalledTimes(1);
    expect(provider.startSession).toHaveBeenCalledTimes(2);
    expect(provider.startSession.mock.calls[0]?.[0]).toMatchObject({
      model: "gpt-5.6-sol",
      reasoningEffort: "high",
    });
    expect(provider.startSession.mock.calls[1]?.[0]).toMatchObject({
      model: "gpt-5.6-terra",
      reasoningEffort: "ultra",
    });

    await app.close();
  });

  it("resolves supervised chat approval requests without leaving the stream open", { timeout: 30_000 }, async () => {
    const provider = new MockApprovalChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();
    const sessionId = "chat-approval-session";

    const responsePromise = app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "edit the file",
        sessionId,
        provider: "codex",
        runtimeMode: "supervised",
      },
    });

    await waitForAssertion(() => expect(provider.approvalEmitted).toBe(true));

    const approval = await app.inject({
      method: "POST",
      url: `/api/sessions/${sessionId}/approve`,
      headers,
      payload: { requestId: "approval-request-1", approved: true },
    });

    expect(approval.statusCode).toBe(200);
    expect(provider.respondToApproval).toHaveBeenCalledWith("mock-session-1", "approval-request-1", true);

    const response = await responsePromise;
    expect(response.statusCode).toBe(200);
    expect(response.body).toContain('"type":"approval_required"');
    expect(response.body).toContain('"request_id":"approval-request-1"');
    expect(response.body).toContain('"type":"done"');

    await app.close();
  });

  it("includes the Jait system prompt in the first external-provider turn without streaming the context trace", { timeout: 30_000 }, async () => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "fix the bug",
        sessionId: "chat-system-prompt-trace-session",
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);

    const firstTurnMessage = provider.sendTurn.mock.calls[0]?.[1];
    expect(typeof firstTurnMessage).toBe("string");
    expect(firstTurnMessage).toContain("Jait session instructions:");
    expect(firstTurnMessage).toContain("Use the todo tool for multi-step work");
    expect(firstTurnMessage).toContain("always use `jait.terminal`");
    expect(firstTurnMessage).not.toContain("## Preambles and progress updates");
    expect(firstTurnMessage).toContain("User request:");
    expect(firstTurnMessage).toContain("fix the bug");

    expect(response.body).not.toContain("\"type\":\"context_flow\"");
    expect(response.body).not.toContain("Jait pasted its external-provider system prompt into this new provider session turn.");

    await app.close();
  });

  it("gives OpenCode the Code Mode tool-calling prompt and Jait MCP servers on its first turn", { timeout: 30_000 }, async () => {
    const provider = new MockOpenCodeChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();
    try {
      const response = await app.inject({
        method: "POST",
        url: "/api/chat",
        headers,
        payload: {
          content: "fix the bug",
          sessionId: "chat-opencode-codemode-session",
          provider: "opencode",
          runtimeMode: "full-access",
        },
      });
      expect(response.statusCode).toBe(200);
      expect(response.body).toContain('"type":"done"');

      const mcpServers = provider.startSession.mock.calls[0]?.[0].mcpServers ?? [];
      expect(mcpServers.map((server) => server.name)).toEqual(expect.arrayContaining(["jait_core", "jait"]));

      const firstTurnMessage = provider.sendTurn.mock.calls[0]?.[1];
      expect(typeof firstTurnMessage).toBe("string");
      expect(firstTurnMessage).toContain("<providerToolCalling>");
      expect(firstTurnMessage).toContain("tools.jait_core.jait_terminal");
      expect(firstTurnMessage).toContain("search({ query:");
      expect(firstTurnMessage).toContain("User request:\nfix the bug");
    } finally {
      await app.close();
    }
  });

  it("records MCP binding activity per Jait session for dead-binding detection", { timeout: 30_000 }, async () => {
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(new MockChatProvider());
    const toolRegistry = createToolRegistry(new SurfaceRegistry());
    const app = await createServer(testConfig, { providerRegistry, toolRegistry });
    const probeSessionId = "mcp-activity-probe-session";
    try {
      const initialize = await app.inject({
        method: "POST",
        url: `/mcp?sessionId=${probeSessionId}&toolSet=core`,
        payload: {
          jsonrpc: "2.0",
          id: 1,
          method: "initialize",
          params: { protocolVersion: "2025-03-26", capabilities: {}, clientInfo: { name: "probe", version: "0" } },
        },
      });
      expect(initialize.statusCode).toBe(200);
      const list = await app.inject({
        method: "POST",
        url: `/mcp?sessionId=${probeSessionId}&toolSet=core`,
        payload: { jsonrpc: "2.0", id: 2, method: "tools/list", params: {} },
      });
      expect(list.statusCode).toBe(200);
      expect(list.json().result.tools.length).toBeGreaterThan(0);

      const activity = getMcpSessionActivity(probeSessionId);
      expect(activity?.initializeCount).toBe(1);
      expect(activity?.toolsListCount).toBe(1);
      expect(activity?.lastToolsCallAt).toBeNull();
    } finally {
      await app.close();
    }
  });

  it("sends the compact external-provider prompt even when the Jait backend is Ollama", { timeout: 30_000 }, async () => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer({
      ...testConfig,
      llmProvider: "ollama",
      ollamaModel: "llama3.2",
    }, { providerRegistry });
    const headers = await authHeaders();

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "fix the bug",
        sessionId: "chat-ollama-cli-system-prompt-session",
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);

    const firstTurnMessage = provider.sendTurn.mock.calls[0]?.[1];
    expect(typeof firstTurnMessage).toBe("string");
    expect(firstTurnMessage).toContain("Jait session instructions:");
    expect(firstTurnMessage).toContain("You are operating inside Jait, a tool-centric coding project.");
    expect(firstTurnMessage).toContain("always use `jait.terminal`");
    expect(firstTurnMessage).not.toContain("The live preview is a controllable browser session.");
    expect(firstTurnMessage).not.toContain("## Preambles and progress updates");

    await app.close();
  });

  it("includes the Jait system prompt in external-provider context trace for reused sessions", { timeout: 30_000 }, async () => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();

    const sessionId = "chat-reused-system-prompt-trace-session";
    await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "first turn",
        sessionId,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "second turn",
        sessionId,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);
    expect(provider.startSession).toHaveBeenCalledTimes(1);

    const secondTurnMessage = provider.sendTurn.mock.calls[1]?.[1];
    expect(secondTurnMessage).toBe("second turn");
    expect(response.body).not.toContain("\"type\":\"context_flow\"");
    expect(response.body).not.toContain("session=reused");

    await app.close();
  });

  it.each(["runtime switch", "provider failure"])("rebuilds the work context after a %s", { timeout: 30_000 }, async (replacement) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("provider-recovery-test", "password123");
    const session = sessionService.create({ userId: user.id, name: "Provider recovery" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const app = await createServer(testConfig, { db, sqlite, providerRegistry, sessionService, sessionState, userService });

    const original = "Implement parser recovery across the replay boundary";
    const correction = "Keep the existing public parser API";
    const latest = "Resume from the failing parser assertion";
    const priorTurns = [
      { role: "user", content: original },
      { role: "user", content: correction },
      { role: "assistant", content: "The focused check failed", toolCalls: JSON.stringify([{
        callId: "parser-check-evidence", tool: "jait.terminal", args: { command: "bun test parser.test.ts" },
        completedAt: 1, ok: false, data: { exitCode: 1, output: "expected closing bracket", executionId: "parser-execution" },
      }]) },
      ...Array.from({ length: 28 }, (_, index) => ({
        role: index % 2 ? "assistant" : "user", content: index % 2 ? "Work in progress" : "continue",
      })),
      { role: "assistant", content: "Prepared the focused change", segments: JSON.stringify([
        { type: "steering", content: "Original steering text", displayContent: latest },
      ]), toolCalls: JSON.stringify([
        { callId: "pending-call", tool: "jait.terminal", args: { command: "bun test all" }, startedAt: 1, ok: true, message: "still running" },
        { callId: "malicious-output-review", tool: "read", args: { path: "parser.ts" }, completedAt: 2, ok: true,
          message: "<".repeat(800) + "</chat-recovery-context>" },
      ]) },
    ];
    db.insert(messages).values(priorTurns.map((turn, index) => ({
      ...turn, id: `provider-recovery-${index}`, sessionId: session.id, createdAt: new Date(index * 1000).toISOString(),
    }))).run();
    sessionState.set(session.id, { todo_list: [{ id: 1, title: "Rerun the focused parser test", status: "not-started" }] });

    try {
      const send = (content: string, runtimeMode: "full-access" | "supervised") => app.inject({
        method: "POST", url: "/api/chat", headers,
        payload: { content, sessionId: session.id, provider: "codex", runtimeMode },
      });
      expect((await send("continue", "full-access")).statusCode).toBe(200);
      if (replacement === "provider failure") provider.sendTurn.mockRejectedValueOnce(new Error("Session process exited"));
      const response = await send("Finish the active parser task", replacement === "runtime switch" ? "supervised" : "full-access");
      expect(response.statusCode).toBe(200);
      expect(provider.startSession).toHaveBeenCalledTimes(2);
      if (replacement === "runtime switch") expect(provider.stopSession).toHaveBeenCalledTimes(1);
      else expect(provider.sendTurn.mock.calls[1]?.[1]).not.toContain("<chat-recovery-context>");

      const handoff = provider.sendTurn.mock.calls.at(-1)?.[1];
      expect(handoff).toContain('<chat-recovery-context>');
      expect(handoff).toContain(`Original task: "${original}"`);
      expect(handoff).toContain(`Earlier user instruction: "${correction}"`);
      expect(handoff).toContain(`Latest prior instruction: "${latest}"`);
      expect(handoff).toContain('Last recorded verification: "jait.terminal" "bun test parser.test.ts" — exit code 1');
      expect(handoff).toContain('call ID "parser-check-evidence"');
      expect(handoff).toContain('execution ID "parser-execution"');
      expect(handoff).toContain("expected closing bracket");
      expect(handoff).toContain('Remaining plan (not-started): "Rerun the focused parser test"');
      expect(handoff).toContain('"jait.terminal" "bun test all" — outcome unknown (call ID "pending-call")');
      expect(handoff).not.toContain("still running");
      expect(handoff?.match(/<\/chat-recovery-context>/g)).toHaveLength(1);
      expect(handoff?.match(/Finish the active parser task/g)).toHaveLength(1);
      expect(handoff).toContain("User request:\nFinish the active parser task");
      expect(response.body).not.toContain("<chat-recovery-context>");
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("persists and streams todo_list updates from Codex todo completions", { timeout: 30_000 }, async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const provider = new MockTodoChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("todo-chat-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Todo Chat" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);

    const app = await createServer(testConfig, {
      db,
      sqlite,
      providerRegistry,
      sessionService,
      sessionState,
      userService,
    });

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers: {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
      },
      payload: {
        content: "track this work with todos",
        sessionId: session.id,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);
    expect(response.body).toContain("\"type\":\"todo_list\"");
    expect(response.body).toContain("\"title\":\"Trace bug\"");

    expect(sessionState.get(session.id, ["todo_list"])).toEqual({
      todo_list: [
        { id: 1, title: "Trace bug", status: "in-progress" },
        { id: 2, title: "Patch bug", status: "not-started" },
      ],
    });

    await app.close();
    sqlite.close();
  });

  it("keeps external-provider tool calls interleaved with text after completion", { timeout: 30_000 }, async () => {
    const provider = new MockInterleavedToolChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();
    const sessionId = "chat-interleaved-tool-segments-session";

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "read then answer",
        sessionId,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);

    const messagesResponse = await app.inject({
      method: "GET",
      url: `/api/sessions/${sessionId}/messages`,
      headers,
    });

    expect(messagesResponse.statusCode).toBe(200);
    const body = messagesResponse.json() as {
      messages: Array<{
        role: string;
        content: string;
        toolCalls?: Array<{ callId: string }>;
        segments?: Array<{ type: string; content?: string; callIds?: string[] }>;
      }>;
    };
    const assistantMessage = body.messages.find((message) => message.role === "assistant");
    expect(assistantMessage?.content).toBe("Before tool.\n\nAfter tool.");
    expect(assistantMessage?.toolCalls?.map((call) => call.callId)).toEqual(["tool-call-1"]);
    expect(assistantMessage?.segments).toEqual([
      { type: "text", content: "Before tool.\n" },
      { type: "toolGroup", callIds: ["tool-call-1"] },
      { type: "text", content: "\nAfter tool." },
    ]);

    await app.close();
  });

  it("clears the streaming flag instead of wedging the session when the requested provider is unavailable", { timeout: 30_000 }, async () => {
    // Regression test: the "!cliProvider" branch used to `return` directly
    // out of the SSE handler, which skipped the activeStreams cleanup that
    // normally runs after the try/catch. That left the session permanently
    // marked as streaming (stuck spinner, queued-forever messages) any time
    // a remote node briefly wasn't advertising the requested provider.
    const providerRegistry = new ProviderRegistry();
    const app = await createServer(testConfig, { providerRegistry });
    const headers = await authHeaders();
    const sessionId = "chat-unavailable-provider-session";

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "hello",
        sessionId,
        provider: "totally-bogus-provider",
        runtimeMode: "full-access",
      },
    });

    expect(response.statusCode).toBe(200);
    expect(response.body).toContain("Unknown provider: totally-bogus-provider");

    const messagesResponse = await app.inject({
      method: "GET",
      url: `/api/sessions/${sessionId}/messages`,
      headers,
    });

    expect(messagesResponse.statusCode).toBe(200);
    expect(messagesResponse.json()).toMatchObject({ streaming: false });

    await app.close();
  });

  it("preserves a cancelled external-provider partial answer after reload", { timeout: 30_000 }, async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const provider = new MockCancelledChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const sessionService = new SessionService(db);
    const userService = new UserService(db);
    const user = userService.createUser("cancelled-chat-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Cancelled Chat" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };

    const app = await createServer(testConfig, {
      db,
      sqlite,
      providerRegistry,
      sessionService,
      userService,
    });

    const responsePromise = app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "start a long answer",
        sessionId: session.id,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    await waitForAssertion(() => expect(provider.partialEmitted).toBe(true));

    const cancelResponse = await app.inject({
      method: "POST",
      url: `/api/sessions/${session.id}/cancel`,
      headers,
    });
    expect(cancelResponse.statusCode).toBe(200);
    expect(cancelResponse.json()).toMatchObject({ ok: true, cancelled: true });
    await responsePromise;

    const messagesResponse = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages`,
      headers,
    });

    expect(messagesResponse.statusCode).toBe(200);
    const body = messagesResponse.json() as {
      messages: Array<{ role: string; content: string; segments?: Array<{ type: string; content?: string }> }>;
    };
    const assistantMessage = body.messages.find((message) => message.role === "assistant");
    expect(assistantMessage?.content).toBe("Partial answer before cancellation.");
    expect(assistantMessage?.segments).toEqual([
      { type: "text", content: "Partial answer before cancellation." },
      { type: "error", content: "Turn cancelled" },
    ]);

    await app.close();
    sqlite.close();
  });

  it("clears streaming when cancellation interrupts a hung provider sendTurn request", { timeout: 10_000 }, async () => {
    const provider = new MockHangingSendTurnChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const sessionService = new SessionService(db);
    const userService = new UserService(db);
    const user = userService.createUser("hung-cancel-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Hung Cancellation" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };

    const app = await createServer(testConfig, {
      db,
      sqlite,
      providerRegistry,
      sessionService,
      userService,
    });

    const responsePromise = app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "start a turn whose provider request hangs",
        sessionId: session.id,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    try {
      await waitForAssertion(() => expect(provider.sendTurn).toHaveBeenCalledTimes(1));

      const cancelResponse = await app.inject({
        method: "POST",
        url: `/api/sessions/${session.id}/cancel`,
        headers,
      });
      expect(cancelResponse.statusCode).toBe(200);
      expect(cancelResponse.json()).toMatchObject({ ok: true, cancelled: true });

      await Promise.race([
        responsePromise,
        new Promise<never>((_, reject) => {
          setTimeout(() => reject(new Error("Timed out waiting for cancelled chat response")), 500);
        }),
      ]);

      expect(provider.interruptTurn).toHaveBeenCalledWith("mock-session-1");
      expect(provider.stopSession).toHaveBeenCalledWith("mock-session-1");
      expect(provider.listenerCountForTest()).toBe(0);

      const approvalResponse = await app.inject({
        method: "POST",
        url: `/api/sessions/${session.id}/approve`,
        headers,
        payload: { requestId: "stale-request", approved: true },
      });
      expect(approvalResponse.statusCode).toBe(409);

      const messagesResponse = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers,
      });
      expect(messagesResponse.statusCode).toBe(200);
      expect(messagesResponse.json()).toMatchObject({ streaming: false });
    } finally {
      provider.release();
      await responsePromise;
      await app.close();
      sqlite.close();
    }
  });

  it("stops a hung CLI session before restart and starts a fresh provider session", { timeout: 10_000 }, async () => {
    const provider = new MockHangingFirstTurnChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const sessionService = new SessionService(db);
    const userService = new UserService(db);
    const user = userService.createUser("hung-restart-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Hung Restart" });
    const token = await signAuthToken(
      { id: user.id, username: user.username },
      testConfig.jwtSecret,
    );
    const headers = { authorization: `Bearer ${token}` };
    const app = await createServer(testConfig, {
      db,
      sqlite,
      providerRegistry,
      sessionService,
      userService,
    });

    const firstResponsePromise = app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "replace this hung turn",
        sessionId: session.id,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });

    try {
      await waitForAssertion(() => expect(provider.sendTurn).toHaveBeenCalledTimes(1));
      const restartResponse = await Promise.race([
        app.inject({
          method: "POST",
          url: `/api/sessions/${session.id}/restart-from`,
          headers,
          payload: {
            messageFromEnd: 0,
            expectedContent: "replace this hung turn",
          },
        }),
        new Promise<never>((_, reject) => {
          setTimeout(() => reject(new Error("Timed out waiting for restart")), 1_000);
        }),
      ]);

      expect(restartResponse.statusCode).toBe(200);
      await firstResponsePromise;
      expect(provider.interruptTurn).toHaveBeenCalledWith("mock-session-1");
      expect(provider.stopSession).toHaveBeenCalledWith("mock-session-1");
      expect(provider.listenerCountForTest()).toBe(0);

      const secondResponse = await app.inject({
        method: "POST",
        url: "/api/chat",
        headers,
        payload: {
          content: "run after restart",
          sessionId: session.id,
          provider: "codex",
          runtimeMode: "full-access",
        },
      });
      expect(secondResponse.statusCode).toBe(200);
      expect(secondResponse.body).toContain("restarted");
      expect(provider.startSession).toHaveBeenCalledTimes(2);
      expect(provider.sendTurn.mock.calls.map(([providerSessionId]) => providerSessionId)).toEqual([
        "mock-session-1",
        "mock-session-2",
      ]);
      expect(provider.listenerCountForTest()).toBe(0);
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("captures estimated metrics for external-provider turns and serves them via the context-flow endpoint", { timeout: 30_000 }, async () => {
    const provider = new MockChatProvider();
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const userService = new UserService(db);
    const user = userService.createUser("cli-metrics-chat-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "CLI Metrics Chat" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };

    const app = await createServer(testConfig, {
      db,
      sqlite,
      providerRegistry,
      sessionService,
      userService,
    });

    const response = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers,
      payload: {
        content: "say ok",
        sessionId: session.id,
        provider: "codex",
        runtimeMode: "full-access",
      },
    });
    expect(response.statusCode).toBe(200);

    // Locate the assistant message's visible index, then lazy-load its flow.
    const messagesResponse = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages`,
      headers,
    });
    expect(messagesResponse.statusCode).toBe(200);
    const messages = messagesResponse.json() as { messages: Array<{ role: string; hasContextFlow?: boolean }> };
    const assistantIndex = messages.messages.findIndex((message) => message.role === "assistant");
    expect(assistantIndex).toBeGreaterThanOrEqual(0);
    expect(messages.messages[assistantIndex]?.hasContextFlow).toBe(true);

    const flowResponse = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages/${assistantIndex}/context-flow`,
      headers,
    });
    expect(flowResponse.statusCode).toBe(200);
    const flow = flowResponse.json() as { contextFlow: { provider: string; rounds: Array<{ metrics?: Record<string, unknown> }> } };
    expect(flow.contextFlow.provider).toBe("codex");
    const metrics = flow.contextFlow.rounds[0]?.metrics;
    expect(metrics).toBeDefined();
    expect(metrics?.durationMs).toBeGreaterThanOrEqual(0);
    expect(metrics?.promptTokens).toBeGreaterThan(0);
    expect(metrics?.completionTokens).toBeGreaterThan(0);
    expect(metrics?.totalTokens).toBeGreaterThan(0);
    expect(metrics?.tokenUsageEstimated).toBe(true);
    // An immediate mock turn can finish within the same millisecond; a rate
    // cannot be calculated when the measured duration is zero.
    if ((metrics?.durationMs as number) > 0) {
      expect(metrics?.tokensPerSecond).toBeGreaterThan(0);
    } else {
      expect(metrics?.tokensPerSecond).toBeUndefined();
    }
    expect(metrics?.contextUsage).toMatchObject({ limit: expect.any(Number), ratio: expect.any(Number) });

    await app.close();
    sqlite.close();
  });

  it("captures reported cumulative usage as per-turn metrics", { timeout: 30_000 }, async () => {
    const provider = new MockChatProvider();
    let turn = 0;
    provider.sendTurn.mockImplementation(async (sessionId: string) => {
      turn += 1;
      provider.emitForTest({
        type: "usage",
        sessionId,
        usage: {
          scope: "session",
          inputTokens: turn === 1 ? 1000 : 1300,
          outputTokens: turn === 1 ? 100 : 160,
          cachedInputTokens: 400,
        },
      });
      provider.emitForTest({ type: "token", sessionId, content: `ok ${turn}` });
      provider.emitForTest({ type: "turn.completed", sessionId });
    });
    const providerRegistry = new ProviderRegistry();
    providerRegistry.register(provider);
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const userService = new UserService(db);
    const user = userService.createUser("cli-reported-metrics-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "CLI Reported Metrics Chat" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const app = await createServer(testConfig, { db, sqlite, providerRegistry, sessionService, userService });

    try {
      for (const content of ["first", "second"]) {
        const response = await app.inject({
          method: "POST",
          url: "/api/chat",
          headers,
          payload: { content, sessionId: session.id, provider: "codex", runtimeMode: "full-access" },
        });
        expect(response.statusCode).toBe(200);
      }

      const rows = sqlite.prepare(`SELECT context_flow FROM messages
        WHERE session_id = ? AND role = 'assistant' ORDER BY created_at, id`).all(session.id) as Array<{ context_flow: string }>;
      const metrics = rows.map((row) => (JSON.parse(row.context_flow) as {
        rounds: Array<{ metrics?: Record<string, unknown> }>;
      }).rounds[0]?.metrics);
      expect(metrics).toHaveLength(2);
      expect(metrics[0]).toMatchObject({
        promptTokens: 1000, completionTokens: 100, totalTokens: 1100, tokenUsageEstimated: false,
      });
      expect(metrics[1]).toMatchObject({
        promptTokens: 300, completionTokens: 60, totalTokens: 360, tokenUsageEstimated: false,
      });
    } finally {
      await app.close();
      sqlite.close();
    }
  });
});

it("marks replies completed after a reader leaves as new unread activity", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const user = userService.createUser("read-marker-owner", "password123");
  const sessionService = new SessionService(db);
  const session = sessionService.create({ userId: user.id });
  const provider = new MockChatProvider();
  const registry = new ProviderRegistry();
  registry.register(provider);
  let observedAt = "";
  const realTouch = sessionService.touch.bind(sessionService);
  vi.spyOn(sessionService, "touch").mockImplementation((id) => {
    realTouch(id);
    // Simulate the reader acknowledging the prompt, then leaving before the reply.
    if (!observedAt) {
      observedAt = sessionService.getById(id)!.lastActiveAt;
      sessionService.markViewed(id, user.id, observedAt);
    }
  });
  const app = await createServer(testConfig, { db, sqlite, sessionService, userService, providerRegistry: registry });
  try {
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const response = await app.inject({
      method: "POST", url: "/api/chat", headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "Reply after I leave", provider: "codex" },
    });
    expect(response.statusCode).toBe(200);
    expect(response.body).toContain('"type":"done"');
    const completed = sessionService.getById(session.id)!;
    expect(Date.parse(completed.lastActiveAt)).toBeGreaterThan(Date.parse(observedAt));
    expect(completed.viewedAt).toBe(observedAt);
  } finally {
    await app.close();
    sqlite.close();
  }
});

it.each([false, true])("keeps remote CLI startup on the selected device (personal=%s)", async (personal) => {
  const { ProjectService } = await import("../services/projects.js");
  const { SurfaceRegistry } = await import("../surfaces/registry.js");
  const { FileSystemSurfaceFactory } = await import("../surfaces/filesystem.js");
  const { RemoteFileSystemSurface } = await import("../surfaces/remote-filesystem.js");
  const { RemoteCliProvider } = await import("../providers/remote-cli-provider.js");
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const user = userService.createUser("windows-project-owner", "password123");
  const projectService = new ProjectService(db);
  const root = "C:\\Users\\jakob\\Tankstelle";
  const node = { id: "windows-node", name: "Windows desktop", platform: "windows", clientId: "connected", providers: ["codex"] };
  const project = projectService.create({ userId: user.id, title: "Tankstelle", rootPath: root, nodeId: node.id });
  const sessionService = new SessionService(db);
  const session = sessionService.create(personal ? { userId: user.id } : { userId: user.id, projectId: project.id, projectPath: root });
  if (personal) sessionService.updateChatSelection(session.id, { nodeId: node.id }, user.id);
  const provider = new MockChatProvider();
  const spies = [
    vi.spyOn(RemoteCliProvider.prototype, "startSession").mockImplementation(provider.startSession),
    vi.spyOn(RemoteCliProvider.prototype, "sendTurn").mockImplementation(provider.sendTurn),
    vi.spyOn(RemoteCliProvider.prototype, "checkAvailability").mockResolvedValue(true),
    vi.spyOn(RemoteCliProvider.prototype, "onEvent").mockImplementation(provider.onEvent.bind(provider)),
    vi.spyOn(RemoteCliProvider.prototype, "stopSession").mockResolvedValue(),
  ];
  const ws = {
    canAccessNode: (_id: string, userId: string | null) => userId === user.id,
    getFsNodes: () => [node], findNodeByDeviceId: () => node,
    broadcast: vi.fn(), broadcastToUser: vi.fn(), registerGatewayFsNode: vi.fn(),
    proxyFsOp: vi.fn(async () => ({ isDirectory: true })),
    publishChatNotification: vi.fn(),
  } as unknown as import("../ws.js").WsControlPlane;
  const surfaceRegistry = new SurfaceRegistry();
  surfaceRegistry.register(new FileSystemSurfaceFactory());
  const remote = new RemoteFileSystemSurface("windows-files", ws);
  if (!personal) {
    await remote.start({ sessionId: session.id, projectRoot: root, nodeId: node.id });
    surfaceRegistry.registerInstance(remote.id, remote);
  }
  const gatewayProvider = new MockChatProvider();
  const registry = new ProviderRegistry();
  registry.register(gatewayProvider);
  const app = await createServer(testConfig, { db, sqlite, sessionService, projectService, userService, surfaceRegistry, ws, providerRegistry: registry, audit: new AuditWriter(db) });
  try {
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const response = await app.inject({ method: "POST", url: "/api/chat", headers: { authorization: `Bearer ${token}` }, payload: { sessionId: session.id, content: "hello", provider: "codex" } });
    expect(response.body).toContain('"type":"done"');
    expect(provider.startSession).toHaveBeenCalledWith(expect.objectContaining({ workingDirectory: personal ? "." : root }));
    expect(surfaceRegistry.getBySession(session.id).map((s) => s.type)).toEqual(personal ? [] : ["remote-filesystem"]);
    expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("OS: Windows");
    expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("Shell: PowerShell");
    expect(ws.publishChatNotification).toHaveBeenCalledExactlyOnceWith(user.id, expect.objectContaining({
      sessionId: session.id, includeToast: true, level: "success", body: "ok",
    }));
    expect(provider.startSession).toHaveBeenCalledOnce();
    expect(gatewayProvider.startSession).not.toHaveBeenCalled();
    if (personal) {
      const headers = { authorization: `Bearer ${token}` };
      const prewarm = await app.inject({ method: "POST", url: "/api/chat/prewarm", headers, payload: { sessionId: session.id, provider: "codex" } });
      expect(prewarm.json().status).toBe("skipped");
      ws.getFsNodes = () => [];
      const offline = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "offline turn", provider: "codex" } });
      expect(offline.body).toContain("unavailable");
      expect(gatewayProvider.startSession).not.toHaveBeenCalled();
      // A filesystem surface left by an earlier project must not override
      // the explicit personal selection when switching back to the gateway.
      await remote.start({ sessionId: session.id, projectRoot: root, nodeId: node.id });
      surfaceRegistry.registerInstance(remote.id, remote);
      const changed = await app.inject({ method: "PATCH", url: `/api/sessions/${session.id}`, headers, payload: { nodeId: "gateway" } });
      expect(changed.statusCode).toBe(200);
      const local = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "gateway turn", provider: "codex" } });
      expect(local.body).toContain('"type":"done"');
      expect(gatewayProvider.startSession).toHaveBeenNthCalledWith(1, expect.objectContaining({ workingDirectory: process.cwd() }));
      await vi.waitFor(() => expect(ws.publishChatNotification).toHaveBeenCalledTimes(3));
      expect(ws.publishChatNotification).toHaveBeenNthCalledWith(2, user.id, expect.objectContaining({
        sessionId: session.id, includeToast: true, level: "error", title: "Chat failed",
      }));
      expect(ws.publishChatNotification).toHaveBeenNthCalledWith(3, user.id, expect.objectContaining({
        sessionId: session.id, includeToast: true, level: "success", body: "ok",
      }));
      expect(gatewayProvider.startSession).toHaveBeenCalledOnce();
      expect(spies[4]).toHaveBeenCalled();
      // A saved binding does not authorize a device after ownership changes.
      sessionService.updateChatSelection(session.id, { nodeId: node.id }, user.id);
      ws.canAccessNode = () => false;
      const denied = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "revoked device", provider: "codex" } });
      expect(denied.statusCode).toBe(403);
      expect(denied.json().error).toBe("NODE_FORBIDDEN");
      expect(gatewayProvider.startSession).toHaveBeenCalledOnce();
    }
  } finally {
    await app.close();
    sqlite.close();
    for (const spy of spies) spy.mockRestore();
  }
});

it("keeps a gateway project on the gateway when Windows surfaces are attached", async () => {
  const { ProjectService } = await import("../services/projects.js");
  const { SurfaceRegistry } = await import("../surfaces/registry.js");
  const { FileSystemSurfaceFactory } = await import("../surfaces/filesystem.js");
  const { RemoteTerminalSurface } = await import("../surfaces/remote-terminal.js");
  const { RemoteFileSystemSurface } = await import("../surfaces/remote-filesystem.js");
  const { RemoteCliProvider } = await import("../providers/remote-cli-provider.js");
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const user = userService.createUser("local-project-owner", "password123");
  const projectService = new ProjectService(db);
  const project = projectService.create({ userId: user.id, title: "Local", rootPath: process.cwd(), nodeId: "gateway" });
  const sessionService = new SessionService(db);
  const session = sessionService.create({ userId: user.id, projectId: project.id, projectPath: process.cwd() });
  const node = { id: "windows-node", name: "Windows desktop", platform: "windows", clientId: "connected", providers: ["codex"] };
  const ws = {
    getFsNodes: () => [node], findNodeByDeviceId: () => node,
    broadcast: vi.fn(), broadcastToUser: vi.fn(), registerGatewayFsNode: vi.fn(),
    proxyTerminalOp: vi.fn(async () => ({ pid: 1, shell: "powershell" })),
  } as unknown as import("../ws.js").WsControlPlane;
  const surfaces = new SurfaceRegistry();
  surfaces.register(new FileSystemSurfaceFactory());
  const terminal = new RemoteTerminalSurface("windows-terminal", ws, node.id);
  await terminal.start({ sessionId: session.id, projectRoot: "C:\\Users\\jakob" });
  surfaces.registerInstance(terminal.id, terminal);
  const remoteFiles = new RemoteFileSystemSurface("windows-files", ws);
  await remoteFiles.start({ sessionId: session.id, projectRoot: "C:\\Users\\jakob", nodeId: node.id });
  surfaces.registerInstance(remoteFiles.id, remoteFiles);
  const provider = new MockChatProvider();
  const registry = new ProviderRegistry();
  registry.register(provider);
  const remoteStart = vi.spyOn(RemoteCliProvider.prototype, "startSession");
  const app = await createServer(testConfig, { db, sqlite, sessionService, projectService, userService, surfaceRegistry: surfaces, ws, providerRegistry: registry, audit: new AuditWriter(db) });
  try {
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const prewarm = await app.inject({ method: "POST", url: "/api/chat/prewarm", headers, payload: { sessionId: session.id, provider: "codex" } });
    expect(prewarm.json().reason).not.toBe("remote-project");
    expect(provider.startSession).toHaveBeenCalledWith(expect.objectContaining({ workingDirectory: process.cwd() }));
    const response = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "hello", provider: "codex" } });
    expect(response.body).toContain('"type":"done"');
    expect(provider.startSession).toHaveBeenCalledWith(expect.objectContaining({ workingDirectory: process.cwd() }));
    expect(remoteStart).not.toHaveBeenCalled();
  } finally {
    await app.close();
    sqlite.close();
    remoteStart.mockRestore();
  }
});

it("keeps a project-less chat with no pinned node on the gateway when Windows surfaces are attached", async () => {
  const { SurfaceRegistry } = await import("../surfaces/registry.js");
  const { FileSystemSurfaceFactory } = await import("../surfaces/filesystem.js");
  const { RemoteTerminalSurface } = await import("../surfaces/remote-terminal.js");
  const { RemoteFileSystemSurface } = await import("../surfaces/remote-filesystem.js");
  const { RemoteCliProvider } = await import("../providers/remote-cli-provider.js");
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const user = userService.createUser("unpinned-chat-owner", "password123");
  const sessionService = new SessionService(db);
  const session = sessionService.create({ userId: user.id });
  const node = { id: "windows-node", name: "Windows desktop", platform: "windows", clientId: "connected", providers: ["codex"] };
  const ws = {
    getFsNodes: () => [node], findNodeByDeviceId: () => node,
    broadcast: vi.fn(), broadcastToUser: vi.fn(), registerGatewayFsNode: vi.fn(),
    proxyTerminalOp: vi.fn(async () => ({ pid: 1, shell: "powershell" })),
  } as unknown as import("../ws.js").WsControlPlane;
  const surfaces = new SurfaceRegistry();
  surfaces.register(new FileSystemSurfaceFactory());
  const terminal = new RemoteTerminalSurface("windows-terminal", ws, node.id);
  await terminal.start({ sessionId: session.id, projectRoot: "C:\\Users\\jakob" });
  surfaces.registerInstance(terminal.id, terminal);
  const remoteFiles = new RemoteFileSystemSurface("windows-files", ws);
  await remoteFiles.start({ sessionId: session.id, projectRoot: "C:\\Users\\jakob", nodeId: node.id });
  surfaces.registerInstance(remoteFiles.id, remoteFiles);
  const provider = new MockChatProvider();
  const registry = new ProviderRegistry();
  registry.register(provider);
  const remoteStart = vi.spyOn(RemoteCliProvider.prototype, "startSession");
  const app = await createServer(testConfig, { db, sqlite, sessionService, userService, surfaceRegistry: surfaces, ws, providerRegistry: registry, audit: new AuditWriter(db) });
  try {
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const response = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "continue", provider: "codex" } });
    expect(response.body).toContain('"type":"done"');
    expect(provider.startSession).toHaveBeenCalledWith(expect.objectContaining({ workingDirectory: process.cwd() }));
    expect(remoteStart).not.toHaveBeenCalled();
  } finally {
    await app.close();
    sqlite.close();
    remoteStart.mockRestore();
  }
});
