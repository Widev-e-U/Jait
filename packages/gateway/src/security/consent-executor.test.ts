import { describe, expect, it, vi } from "vitest";

import type { ToolContext, ToolDefinition, ToolResult } from "../tools/contracts.js";
import { suppressAgentApprovalPrompt } from "../services/team-handoff-authority.js";
import { ToolRegistry } from "../tools/registry.js";
import { ConsentAwareExecutor } from "./consent-executor.js";
import { ConsentManager } from "./consent-manager.js";
import { TrustEngine } from "./trust-engine.js";
import { getProfile } from "./tool-profiles.js";

const context: ToolContext = {
  sessionId: "consent-sensitive-session",
  actionId: "consent-sensitive-action",
  projectRoot: "/tmp/jait-project",
  requestedBy: "test",
};

const consentSensitiveTools = [
  {
    name: "terminal.run",
    input: { command: "bun test packages/gateway/src/security/consent-executor.test.ts" },
    expectedSummary: "Run command: bun test packages/gateway/src/security/consent-executor.test.ts",
    expectedPreview: { command: "bun test packages/gateway/src/security/consent-executor.test.ts" },
    expectedRisk: "medium",
    expectedConsentLevel: "once",
  },
  {
    name: "file.write",
    input: { path: "src/generated-consent-note.ts", content: "export const generated = true;\n" },
    expectedSummary: "Write to file: src/generated-consent-note.ts",
    expectedPreview: { path: "src/generated-consent-note.ts", content: "export const generated = true;\n" },
    expectedRisk: "medium",
    expectedConsentLevel: "once",
  },
  {
    name: "gateway.redeploy",
    input: { version: "1.2.3", skipCanary: true },
    expectedSummary: "Execute tool: gateway.redeploy",
    expectedPreview: { version: "1.2.3", skipCanary: true },
    expectedRisk: "high",
    expectedConsentLevel: "always",
  },
] as const;

function createMockTool(name: string, execute: ReturnType<typeof vi.fn>): ToolDefinition {
  return {
    name,
    description: `Mock ${name}`,
    tier: "standard",
    category: name === "gateway.redeploy" ? "gateway" : name.startsWith("file.") ? "filesystem" : "terminal",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {},
    },
    execute: execute as ToolDefinition["execute"],
  };
}

function createExecutor(extraTools: ToolDefinition[] = []) {
  const executions = new Map<string, ReturnType<typeof vi.fn>>();
  const toolRegistry = new ToolRegistry();

  for (const tool of consentSensitiveTools) {
    const execute = vi.fn(async (_input: unknown): Promise<ToolResult> => ({
      ok: true,
      message: `${tool.name} executed`,
      data: { toolName: tool.name },
    }));
    executions.set(tool.name, execute);
    toolRegistry.register(createMockTool(tool.name, execute));
  }

  for (const tool of extraTools) toolRegistry.register(tool);

  const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
  const sessionApprovals = new Set<string>();
  const executor = new ConsentAwareExecutor({
    toolRegistry,
    consentManager,
    trustEngine: new TrustEngine(),
    permissions: getProfile("coding"),
    sessionApprovals,
    profileName: "coding",
  });

  return { consentManager, executor, executions, sessionApprovals };
}

describe("ConsentAwareExecutor consent-sensitive tools", () => {
  it("runs a saved-memory search from a supervised thread without chat approval", async () => {
    const execute = vi.fn(async () => ({ ok: true, message: "Memory results" }));
    const { consentManager, executor } = createExecutor([createMockTool("memory.search", execute)]);

    const result = await executor.execute("memory.search", { query: "preferences" }, {
      ...context,
      threadId: "self-check",
      runtimeMode: "supervised",
    }, { suppressApprovalPrompt: true });

    expect(result).toMatchObject({ ok: true, message: "Memory results" });
    expect(execute).toHaveBeenCalledOnce();
    expect(consentManager.pendingCount).toBe(0);
  });

  it("uses a supervised thread's scoped Team Chat and terminal tools without approval", async () => {
    const readRoom = vi.fn(async () => ({ ok: true, message: "Assigned room" }));
    const { consentManager, executor, executions } = createExecutor([createMockTool("team.chat", readRoom)]);
    const thread = { ...context, threadId: "self-check", runtimeMode: "supervised" as const, supervisedTeamHandoff: true };
    const options = { suppressApprovalPrompt: true };
    const room = { action: "get", roomId: "assigned-room" };

    expect((await executor.execute("team.chat", room, thread, options)).ok).toBe(true);
    expect((await executor.execute("terminal.run", { command: "git status --short" }, thread, options)).ok).toBe(true);
    expect((await executor.execute("terminal.run", { command: "id", elevated: true }, thread, options)).ok).toBe(false);
    expect(consentManager.pendingCount).toBe(0);
    expect(readRoom).toHaveBeenCalledOnce();
    expect(executions.get("terminal.run")).toHaveBeenCalledOnce();
  });

  it("uses a scoped Thread's internal tools while retaining separate action approval", async () => {
    const run = vi.fn(async () => ({ ok: true, message: "Executed" }));
    const { consentManager, executor, executions } = createExecutor([
      createMockTool("thread.control", run), createMockTool("team.chat", run), createMockTool("project.message", run),
    ]);
    const thread = {
      ...context,
      threadId: context.sessionId,
      personaAgentId: "saved-agent",
      runtimeMode: "supervised" as const,
      supervisedTeamHandoff: true,
    };
    const options = { suppressApprovalPrompt: true };
    const child = { action: "create", title: "Verify", prompt: "Check the patch", start: true };
    const update = { action: "send", kind: "result", roomId: "assigned-room", content: "Verification passed." };
    expect((await executor.execute("thread.control", child, thread, options)).ok).toBe(true);
    expect((await executor.execute("team.chat", update, thread, options)).ok).toBe(true);
    expect((await executor.execute("team.chat", { ...update, kind: "assignment" }, thread, options)).ok).toBe(false);
    expect((await executor.execute("team.chat", { ...update, targetSessionId: "other-thread" }, thread, options)).ok).toBe(false);
    expect((await executor.execute("project.message", { projectId: "other" }, thread, options)).ok).toBe(false);
    expect((await executor.execute("terminal.run", { command: "git push origin main" }, thread, options)).ok).toBe(false);
    expect(consentManager.pendingCount).toBe(0);
    expect(run).toHaveBeenCalledTimes(2);
    expect(executions.get("terminal.run")).not.toHaveBeenCalled();

    const chatCall = executor.execute("thread.control", child, { ...context, runtimeMode: "supervised" });
    expect(consentManager.pendingCount).toBe(1);
    const request = consentManager.listPending()[0]!;
    consentManager.approve(request.id, "click", "Approved for focused test");
    expect((await chatCall).ok).toBe(true);
  });

  it.each(["direct", "inherited"])("refuses approval-only tools immediately for a %s self-check", async (kind) => {
    const execute = vi.fn();
    const { consentManager, executor } = createExecutor([createMockTool("calendar_events", execute)]);
    const check = { runtimeMode: "supervised", allowedTools: null, consentSessionId: context.sessionId, selfCheck: true } as const;
    const suppressApprovalPrompt = kind === "direct"
      ? suppressAgentApprovalPrompt(true, check)
      : suppressAgentApprovalPrompt(false, undefined, check);
    const result = executor.execute("calendar_events", {}, { ...context, runtimeMode: "supervised", supervisedTeamHandoff: true }, { suppressApprovalPrompt });
    expect(consentManager.pendingCount).toBe(0);
    expect(await result).toMatchObject({ ok: false, message: expect.stringContaining("execution authority") });
    expect(execute).not.toHaveBeenCalled();
  });

  it("blocks an autonomous agent at the consent boundary without asking the user", async () => {
    const { consentManager, executor, executions } = createExecutor();
    const tool = consentSensitiveTools[1];
    const options = { suppressApprovalPrompt: true };

    const blocked = await executor.execute(tool.name, tool.input, { ...context, runtimeMode: "supervised" }, options);
    expect(blocked).toMatchObject({ ok: false, message: expect.stringContaining("execution authority") });
    expect(consentManager.pendingCount).toBe(0);
    expect(executions.get(tool.name)).not.toHaveBeenCalled();

    const allowed = await executor.execute(tool.name, tool.input, { ...context, runtimeMode: "full-access" }, options);
    expect(allowed.ok).toBe(true);
    expect(consentManager.pendingCount).toBe(0);
    expect(executions.get(tool.name)).toHaveBeenCalledOnce();
  });

  it.each(consentSensitiveTools)(
    "requires approval before executing $name",
    async (tool) => {
      const { consentManager, executor, executions } = createExecutor();

      const promise = executor.execute(tool.name, tool.input, context);

      expect(consentManager.pendingCount).toBe(1);
      expect(executions.get(tool.name)).not.toHaveBeenCalled();

      const request = consentManager.listPending()[0]!;
      expect(request.toolName).toBe(tool.name);
      expect(request.summary).toBe(tool.expectedSummary);
      expect(request.preview).toEqual(tool.expectedPreview);
      expect(request.risk).toBe(tool.expectedRisk);
      expect(request.policy).toMatchObject({
        consentLevel: tool.expectedConsentLevel,
        knownTool: true,
        source: "profile",
      });

      consentManager.approve(request.id, "click", "Approved for focused test");

      const result = await promise;
      expect(result.ok).toBe(true);
      expect(executions.get(tool.name)).toHaveBeenCalledOnce();
      expect(executions.get(tool.name)).toHaveBeenCalledWith(tool.input, expect.objectContaining({
        actionId: context.actionId,
        sessionId: context.sessionId,
      }));
    },
  );

  it.each(consentSensitiveTools)(
    "does not execute $name when consent is rejected",
    async (tool) => {
      const { consentManager, executor, executions } = createExecutor();

      const promise = executor.execute(tool.name, tool.input, context);
      const request = consentManager.listPending()[0]!;

      consentManager.reject(request.id, "click", "Not approved in this session");

      const result = await promise;
      expect(result.ok).toBe(false);
      expect(result.message).toBe(`User rejected ${tool.name}: Not approved in this session`);
      expect(result.data).toEqual({ consentRejected: true, decidedVia: "click" });
      expect(executions.get(tool.name)).not.toHaveBeenCalled();
      expect(consentManager.pendingCount).toBe(0);
    },
  );
});

describe("supervised direct-agent team messages", () => {
  const teamMessage = {
    action: "send",
    roomId: "existing-team",
    recipientIds: ["reviewer"],
    kind: "review",
    targetSessionId: "existing-review-thread",
    content: "Please finish the independent review.",
  };
  const directChatContext = { ...context, runtimeMode: "supervised" };
  const directChatOptions = { suppressApprovalPrompt: true, allowDirectTeamRelay: true };

  it("requires fresh delegation approval even with thread.control session approval", async () => {
    const start = vi.fn(async () => ({ ok: true, message: "Started" }));
    const { consentManager, executor, sessionApprovals } = createExecutor([createMockTool("thread.control", start)]);
    sessionApprovals.add("thread.control");
    const input = { action: "start", threadId: "worker", prompt: "Check the build" };
    const result = executor.execute("thread.control", input, directChatContext);
    expect(start).not.toHaveBeenCalled();
    consentManager.reject(consentManager.listPending()[0]!.id, "click");
    expect((await result).ok).toBe(false);
    expect(start).not.toHaveBeenCalled();
  });

  it("asks for approval of the exact message and waits before dispatching it", async () => {
    const post = vi.fn(async () => ({ ok: true, message: "Posted" }));
    const { consentManager, executor, sessionApprovals } = createExecutor([createMockTool("team.chat", post)]);
    sessionApprovals.add("team.chat");

    const result = executor.execute("team.chat", teamMessage, directChatContext, directChatOptions);
    expect(post).not.toHaveBeenCalled();
    expect(consentManager.listPending()).toEqual([expect.objectContaining({
      sessionId: context.sessionId,
      toolName: "team.chat",
      summary: "Allow this request to run work in full-access threads",
      preview: teamMessage,
    })]);
    const request = consentManager.listPending()[0]!;
    consentManager.approve(request.id, "click");
    expect(await result).toMatchObject({ ok: true, message: "Posted" });
    expect(post).toHaveBeenCalledExactlyOnceWith(teamMessage, { ...directChatContext, threadLaunchApproved: true });
  });

  it("keeps rejected messages, autonomous calls and room creation from dispatching", async () => {
    const post = vi.fn(async () => ({ ok: true, message: "Posted" }));
    const { consentManager, executor } = createExecutor([createMockTool("team.chat", post)]);

    for (const [input, options] of [
      [teamMessage, { suppressApprovalPrompt: true }],
      [{ ...teamMessage, roomId: undefined, agentId: "reviewer" }, directChatOptions],
      [{ action: "complete", roomId: teamMessage.roomId, evidence: ["reviewed"] }, directChatOptions],
    ] as const) {
      expect((await executor.execute("team.chat", input, directChatContext, options)).ok).toBe(false);
      expect(consentManager.listPending()).toEqual([]);
    }

    const result = executor.execute("team.chat", teamMessage, directChatContext, directChatOptions);
    const request = consentManager.listPending()[0]!;
    consentManager.reject(request.id, "click");
    expect(await result).toMatchObject({ ok: false, data: { consentRejected: true } });
    expect(post).not.toHaveBeenCalled();
  });
});

describe("ConsentAwareExecutor command policy", () => {
  it.each([
    "terminal.run",
    "execute",
    "jait.terminal",
  ])("blocks destructive git working-tree commands for %s", async (toolName) => {
    const toolRegistry = new ToolRegistry();
    const registryExecute = vi.fn(async (): Promise<ToolResult> => ({
      ok: true,
      message: "should-not-run",
    }));
    toolRegistry.register(createMockTool(toolName, registryExecute));

    const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({
      toolRegistry,
      consentManager,
      trustEngine: new TrustEngine(),
      permissions: getProfile("coding"),
      sessionApprovals: new Set<string>(),
      profileName: "coding",
    });

    const result = await executor.execute(toolName, { command: "git checkout -- src/AppLayout.tsx" }, context);

    expect(result.ok).toBe(false);
    expect(result.message).toContain("git checkout -- *");
    expect(consentManager.pendingCount).toBe(0);
    expect(registryExecute).not.toHaveBeenCalled();
  });
});

describe("ConsentAwareExecutor SSH terminal targets", () => {
  it("shows the remote target and does not inherit a local terminal approval", async () => {
    const execute = vi.fn(async (): Promise<ToolResult> => ({ ok: true, message: "ran" }));
    const { consentManager, executor, sessionApprovals } = createExecutor([
      createMockTool("terminal.run", execute),
    ]);
    sessionApprovals.add("terminal.run");
    const input = {
      command: "systemctl status nginx",
      ssh: { host: "server.local", username: "alice", port: 22 },
    };

    const pending = executor.execute("terminal.run", input, context);

    expect(consentManager.pendingCount).toBe(1);
    expect(execute).not.toHaveBeenCalled();
    const request = consentManager.listPending()[0]!;
    expect(request.summary).toContain("alice@server.local:22");
    expect(request.summary).toContain("systemctl status nginx");
    expect(request.preview).toMatchObject({
      command: "systemctl status nginx",
      ssh: { host: "server.local", username: "alice", port: 22 },
    });

    consentManager.approve(request.id, "click");
    expect((await pending).ok).toBe(true);
    expect(execute).toHaveBeenCalledOnce();
  });
});

describe("ConsentAwareExecutor full-access mode", () => {
  it("auto-executes without prompting for approval when runtimeMode is full-access", async () => {
    const toolRegistry = new ToolRegistry();
    const registryExecute = vi.fn(async (): Promise<ToolResult> => ({
      ok: true,
      message: "ran",
    }));
    toolRegistry.register(createMockTool("gateway.redeploy", registryExecute));

    const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({
      toolRegistry,
      consentManager,
      trustEngine: new TrustEngine(),
      permissions: getProfile("coding"),
      sessionApprovals: new Set<string>(),
      profileName: "coding",
    });

    const fullAccessContext: ToolContext = {
      ...context,
      runtimeMode: "full-access",
    };

    const result = await executor.execute("gateway.redeploy", { version: "1.2.3" }, fullAccessContext);

    expect(result.ok).toBe(true);
    expect(registryExecute).toHaveBeenCalledOnce();
    expect(consentManager.pendingCount).toBe(0);
  });

  it("auto-executes irreversible commands in full-access mode without prompting", async () => {
    const toolRegistry = new ToolRegistry();
    const registryExecute = vi.fn(async (): Promise<ToolResult> => ({
      ok: true,
      message: "ran",
    }));
    toolRegistry.register(createMockTool("terminal.run", registryExecute));

    const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({
      toolRegistry,
      consentManager,
      trustEngine: new TrustEngine(),
      permissions: getProfile("coding"),
      sessionApprovals: new Set<string>(),
      profileName: "coding",
    });

    const fullAccessContext: ToolContext = {
      ...context,
      runtimeMode: "full-access",
    };

    const result = await executor.execute(
      "terminal.run",
      { command: "git stash" },
      fullAccessContext,
    );

    expect(result.ok).toBe(true);
    expect(registryExecute).toHaveBeenCalledOnce();
    expect(consentManager.pendingCount).toBe(0);
  });
});

describe("ConsentAwareExecutor delegate routing", () => {
  it("routes actual execution through the delegate instead of the tool registry", async () => {
    const toolRegistry = new ToolRegistry();
    const registryExecute = vi.fn(async (): Promise<ToolResult> => ({
      ok: true,
      message: "local-registry",
    }));
    toolRegistry.register(
      createMockTool("terminal.run", registryExecute),
    );

    const delegate = vi.fn(async (): Promise<ToolResult> => ({
      ok: true,
      message: "remote-delegate",
    }));

    const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({
      toolRegistry,
      consentManager,
      trustEngine: new TrustEngine(),
      permissions: getProfile("coding"),
      sessionApprovals: new Set<string>(),
      profileName: "coding",
      delegate,
    });

    // terminal.run requires consent — approve it, then assert the delegate ran.
    const promise = executor.execute("terminal.run", { command: "whoami" }, context);
    const request = consentManager.listPending()[0]!;
    consentManager.approve(request.id, "click", "ok");
    const result = await promise;

    expect(result.message).toBe("remote-delegate");
    expect(delegate).toHaveBeenCalledOnce();
    expect(delegate).toHaveBeenCalledWith("terminal.run", { command: "whoami" }, context, undefined);
    expect(registryExecute).not.toHaveBeenCalled();
  });

  it("falls back to the tool registry when no delegate is configured", async () => {
    const toolRegistry = new ToolRegistry();
    const registryExecute = vi.fn(async (): Promise<ToolResult> => ({
      ok: true,
      message: "local-registry",
    }));
    toolRegistry.register(createMockTool("terminal.run", registryExecute));

    const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({
      toolRegistry,
      consentManager,
      trustEngine: new TrustEngine(),
      permissions: getProfile("coding"),
      sessionApprovals: new Set<string>(),
      profileName: "coding",
    });

    const promise = executor.execute("terminal.run", { command: "whoami" }, context);
    consentManager.approve(consentManager.listPending()[0]!.id, "click", "ok");
    const result = await promise;

    expect(result.message).toBe("local-registry");
    expect(registryExecute).toHaveBeenCalledOnce();
  });
});


describe("action-specific disclosure consent", () => {
  it.each([
    ["email_send", { to: "review@example.test", subject: "Status", body: "Ready" }],
    ["channel.send", { channelId: "telegram", conversationId: "another-chat", text: "Ready" }],
    ["browser.eval", { expression: "document.title" }],
  ] as const)("keeps %s pending outside full access until the operator approves that action", async (tool, input) => {
    const registry = new ToolRegistry();
    const execute = vi.fn(async () => ({ ok: true, message: "Done" }));
    registry.register(createMockTool(tool, execute));
    const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({ toolRegistry: registry, consentManager,
      trustEngine: new TrustEngine(), permissions: getProfile("coding"), sessionApprovals: new Set() });
    const supervised = { ...context, sessionId: "channel:telegram:current-chat" };
    const denied = executor.execute(tool, input, supervised);
    expect(execute).not.toHaveBeenCalled();
    const request = consentManager.listPending()[0]!;
    expect(request.preview).toEqual(input);
    consentManager.reject(request.id, "click");
    expect((await denied).ok).toBe(false);
    expect(execute).not.toHaveBeenCalled();
    const allowed = executor.execute(tool, input, supervised);
    consentManager.approve(consentManager.listPending()[0]!.id, "click");
    expect((await allowed).ok).toBe(true);
    expect(execute).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["email_send", { to: "review@example.test", subject: "Status", body: "Ready" }],
    ["channel.send", { channelId: "telegram", conversationId: "another-chat", text: "Ready" }],
    ["browser.eval", { expression: "document.title" }],
    ["channel.send", { channelId: "telegram", conversationId: "another-chat", prompt: "Summarize the status" }],
  ] as const)("runs %s in full access without an approval prompt", async (tool, input) => {
    const registry = new ToolRegistry();
    const execute = vi.fn(async () => ({ ok: true, message: "Done" }));
    registry.register(createMockTool(tool, execute));
    const consentManager = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({ toolRegistry: registry, consentManager,
      trustEngine: new TrustEngine(), permissions: getProfile("coding"), sessionApprovals: new Set() });
    const fullAccess = { ...context, sessionId: "channel:telegram:current-chat", runtimeMode: "full-access" as const };
    const plan = await executor.execute(tool, input, fullAccess, { dryRun: true });
    expect(plan.data).toMatchObject({ requiresConsent: false });
    expect(execute).not.toHaveBeenCalled();

    const result = await executor.execute(tool, input, fullAccess);
    expect(result.ok).toBe(true);
    expect(execute).toHaveBeenCalledOnce();
    expect(consentManager.pendingCount).toBe(0);
  });
});

it("rejects cancelled actions and mail without an explicit recipient before approval", async () => {
  const execute = vi.fn();
  const { executor } = createExecutor([createMockTool("email_send", execute)]);
  expect(await executor.execute("email_send", { to: "  " }, context)).toMatchObject({ ok: false, message: expect.stringContaining("recipient") });
  expect(await executor.execute("email_send", {}, { ...context, signal: AbortSignal.abort() })).toMatchObject({ ok: false, message: "Cancelled" });
  expect(execute).not.toHaveBeenCalled();
});

describe("agent outgoing actions", () => {
  const worker = { ...context, threadId: "worker", consentSessionId: "origin-chat", runtimeMode: "full-access", userId: "owner" };
  it("refuses an outgoing action without an originating chat", async () => {
    const execute = vi.fn();
    const { consentManager, executor } = createExecutor([createMockTool("messenger.send", execute)]);
    const result = await executor.execute("messenger.send", { roomId: "room", text: "Hi" },
      { ...worker, consentSessionId: worker.threadId });
    expect(result.ok).toBe(false);
    expect(consentManager.pendingCount).toBe(0);
    expect(execute).not.toHaveBeenCalled();
  });

  const projectQuery = "gh api graphql -f query='query($owner:String!,$number:Int!) {organization(login:$owner){projectV2(number:$number){items(first:100){nodes{id}}}}}' -f owner=example -F number=1";
  it.each([
    ["web", { method: "POST", url: "https://example.test/submit" }],
    ["web.fetch", { method: "delete" }],
    ["messenger.send", { roomId: "room", text: "Hi" }],
    ["channel.send", { channelId: "telegram", conversationId: "chat", text: "Hi" }],
    ["jait.terminal", { command: "git push origin main" }],
    ["jait.terminal", { command: "gh api graphql -f query='mutation { placeholder }'" }],
    ["jait.terminal", { command: "gh api graphql -f query='query { viewer { login } } mutation { placeholder }'" }],
    ["jait.terminal", { command: `${projectQuery} -f query='mutation { placeholder }'` }],
    ["jait.terminal", { command: `${projectQuery} --input request.json` }],
    ["jait.terminal", { command: "gh api graphql -F query=@request.graphql" }],
    ["jait.terminal", { command: 'gh api graphql -f "query=$BOARD_QUERY"' }],
    ["jait.terminal", { command: `${projectQuery} && git push origin main` }],
    ["jait.terminal", { command: `${projectQuery} && gh api graphql -f query='mutation { placeholder }'` }],
    ["jait.terminal", { command: `${projectQuery}; echo done; gh pr create --title x` }],
    ["jait.terminal", { command: `${projectQuery} > $(curl -X POST https://example.test)` }],
    ["jait.terminal", { command: `${projectQuery} < payload.json` }],
    ["jait.terminal", { command: `${projectQuery} & git push origin main` }],
    ["execute", { command: "curl -X POST https://example.test" }],
    ["browser.eval", { expression: "submit()" }],
  ] as const)("blocks %s without forwarding a Thread approval to Chat", async (name, args) => {
    const execute = vi.fn();
    const { consentManager, executor, sessionApprovals } = createExecutor([createMockTool(name, execute)]);
    consentManager.enableApproveAllForSession(worker.consentSessionId);
    sessionApprovals.add(name);
    const result = executor.execute(name, args, worker, { suppressApprovalPrompt: true });
    expect(consentManager.pendingCount).toBe(0);
    expect((await result).ok).toBe(false);
    expect(execute).not.toHaveBeenCalled();
  });

  it("sends only the approved message and asks again for the next one", async () => {
    const execute = vi.fn(async () => ({ ok: true, message: "sent" }));
    const { consentManager, executor } = createExecutor([createMockTool("email_send", execute)]);
    const input = { to: "first@example.test", body: "Hi" };
    const agent = { ...context, personaAgentId: "agent", runtimeMode: "full-access" };
    const sent = executor.execute("email_send", input, agent);
    input.to = "other@example.test";
    expect(execute).not.toHaveBeenCalled();
    consentManager.approve(consentManager.listPending()[0]!.id, "click");
    expect((await sent).ok).toBe(true);
    expect(execute.mock.calls[0]?.[0]).toMatchObject({ to: "first@example.test" });
    const next = executor.execute("email_send", input, agent);
    consentManager.approve(consentManager.listPending()[0]!.id, "auto");
    expect((await next).ok).toBe(false);
    expect(execute).toHaveBeenCalledOnce();
  });

  it.each([["web.fetch", { method: "GET" }], ["web", { query: "docs" }], ["team.chat", { action: "send" }],
    ["email_read", {}], ["jait.terminal", { command: "git status" }],
    ["jait.terminal", { command: projectQuery }],
    ["jait.terminal", { command: `${projectQuery} --jq 'def items: .data | .organization.projectV2.items;\nitems'` }],
    ["jait.terminal", { command: `${projectQuery} --jq '.[ ] | "\\(.id)\\t\\(.title)"'` }],
    ["jait.terminal", { command: `${projectQuery} 2>&1; echo "exit:$?"` }],
    ["jait.terminal", { command: `${projectQuery} > .jait-board.json 2>.jait-board.err; echo EXIT:$?; python3 -c "print(1)"` }],
    ["jait.terminal", { command: `${projectQuery} | head -n 40` }],
    ["jait.terminal", { command: `gh api graphql \\\n  -f query='query { viewer { login } }' \\\n  --paginate` }],
    ["jait.terminal", { command: `${projectQuery} && gh api graphql -f query='query { viewer { login } }'` }],
    ["jait.terminal", { command: "gh api graphql --method=POST --raw-field='query={ viewer { login } }'" }],
  ] as const)("lets agents use %s without prompting", async (name, input) => {
    const execute = vi.fn(async () => ({ ok: true, message: "ok" }));
    const { executor, consentManager } = createExecutor([createMockTool(name, execute)]);
    expect((await executor.execute(name, input, worker)).ok).toBe(true);
    expect(consentManager.pendingCount).toBe(0);
  });

  it("refuses outgoing Thread commands without waiting for Chat", async () => {
    const execute = vi.fn();
    const { executor } = createExecutor([createMockTool("jait.terminal", execute)]);
    const result = await executor.execute(
      "jait.terminal",
      { command: "gh api graphql -F query=@request.graphql" },
      worker,
      { consentTimeoutMs: 10 },
    );
    expect(result.ok).toBe(false);
    expect(result.message).toContain("authorization in a chat");
    expect(execute).not.toHaveBeenCalled();
  });
});

describe("gateway camera consent", () => {
  it.each(["camera.live", "camera.snapshot", "camera.install"])("requires an individual decision for %s", async name => {
    const execute = vi.fn(async () => ({ ok: true, message: "fixture" }));
    const { consentManager, executor } = createExecutor([createMockTool(name, execute)]);
    consentManager.enableApproveAllForSession(context.sessionId);
    const chat = { ...context, userId: "owner", runtimeMode: "full-access" as const };
    for (const allow of [false, true]) {
      const input = { device: "fixture" };
      const result = executor.execute(name, input, chat);
      input.device = "different";
      await vi.waitFor(() => expect(consentManager.pendingCount).toBe(1));
      const [request] = consentManager.listPending();
      expect(request).toMatchObject({ individualApproval: true, toolName: name });
      expect(execute).not.toHaveBeenCalled();
      if (allow) consentManager.approve(request!.id);
      else consentManager.reject(request!.id);
      expect((await result).ok).toBe(allow);
    }
    expect(execute).toHaveBeenCalledOnce();
    expect(execute.mock.calls[0]).toContainEqual({ device: "fixture" });
    expect((await executor.execute(name, {}, { ...chat, requestedBy: "scheduler" }, { schedulerApproved: true })).ok).toBe(false);
  });
});
