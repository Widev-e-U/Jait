import Fastify from "fastify";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { ConsentAwareExecutor, type ExecuteOptions } from "../security/consent-executor.js";
import { ConsentManager } from "../security/consent-manager.js";
import { ControlAccess } from "../security/control-access.js";
import { signAuthToken } from "../security/http-auth.js";
import { TrustEngine } from "../security/trust-engine.js";
import type { AuditWriter } from "../services/audit.js";
import { SessionService } from "../services/sessions.js";
import { UserService } from "../services/users.js";
import type { ToolContext } from "../tools/contracts.js";
import { ToolRegistry } from "../tools/registry.js";
import { registerConsentRoutes } from "./consent.js";

const assist = "homeassistant.assist";
const callService = "homeassistant.call_service";
const approvalsUrl = "/api/consent/tool-approvals";
const lightRequest = { text: "Schalte das Licht im Schlafzimmer aus", language: "de" };

describe("saved tool approvals", () => {
  let opened: Awaited<ReturnType<typeof openDatabase>>;
  let app: ReturnType<typeof Fastify>;
  let manager: ConsentManager;
  let executor: ConsentAwareExecutor;
  let registry: ToolRegistry;
  let context: ToolContext;
  let otherContext: ToolContext;
  let headers: { authorization: string };
  let other: { authorization: string };
  const run = vi.fn(async () => ({ ok: true, message: "Executed test tool" }));

  function createExecutor(consentManager: ConsentManager) {
    return new ConsentAwareExecutor({
      toolRegistry: registry, consentManager, trustEngine: new TrustEngine(),
      permissions: new Map([[assist, { toolName: assist, consentLevel: "once", risk: "medium", description: "Ask Home Assistant" }]]),
      sessionApprovals: new Set<string>(),
    });
  }

  function execute(name: string, input: unknown, ctx = context, options?: ExecuteOptions) {
    return executor.execute(name, input, ctx, options);
  }

  beforeEach(async () => {
    run.mockClear();
    opened = await openDatabase(":memory:");
    migrateDatabase(opened.sqlite);
    const users = new UserService(opened.db);
    const sessions = new SessionService(opened.db);
    const owner = users.createUser("owner", "owner-test-password");
    const visitor = users.createUser("visitor", "visitor-test-password");
    const sessionId = sessions.create({ userId: owner.id, name: "GPT Live" }).id;
    const otherSessionId = sessions.create({ userId: visitor.id, name: "Chat" }).id;
    context = { sessionId, userId: owner.id, actionId: "tool-call", projectRoot: "", requestedBy: "voice-assistant" };
    otherContext = { ...context, sessionId: otherSessionId, userId: visitor.id, requestedBy: "agent" };
    registry = new ToolRegistry();
    for (const name of [assist, callService, "terminal.run", "settings.update"]) {
      registry.register({
        name, description: name, tier: "standard", category: "network", source: "builtin",
        parameters: { type: "object", properties: { text: { type: "string" }, language: { type: "string" } } }, execute: run,
      });
    }
    manager = new ConsentManager({ db: opened.db });
    executor = createExecutor(manager);
    const config = { ...loadConfig(), jwtSecret: "account-tool-approval-test-secret" };
    app = Fastify();
    registerConsentRoutes(app, manager, { write: vi.fn() } as unknown as AuditWriter, {
      config, access: new ControlAccess(sessions, undefined, manager), toolRegistry: registry,
    });
    headers = { authorization: "Bearer " + await signAuthToken(owner, config.jwtSecret) };
    other = { authorization: "Bearer " + await signAuthToken(visitor, config.jwtSecret) };
  });

  afterEach(async () => {
    manager.cancelAll();
    await app.close();
    opened.sqlite.close();
  });

  it("announces the hold before acting, saves it for later chats, and asks again after removal", async () => {
    const announce = vi.fn();
    const result = execute(assist, lightRequest, context, { onApprovalRequired: announce });
    const [request] = manager.listPending(context.sessionId);
    expect(request).toMatchObject({ canApproveForever: true, summary: expect.stringContaining(lightRequest.text) });
    expect(announce).toHaveBeenCalledOnce();
    expect(run).not.toHaveBeenCalled();
    const url = `/api/consent/${request!.id}/approve`;
    expect((await app.inject({ method: "POST", url, headers: other, payload: { scope: "forever" } })).statusCode).toBe(404);
    expect((await app.inject({ method: "POST", url, headers, payload: { scope: "forever" } })).statusCode).toBe(200);
    await expect(result).resolves.toMatchObject({ ok: true });
    expect(run).toHaveBeenCalledOnce();

    const reloaded = new ConsentManager({ db: opened.db });
    expect(reloaded.listToolApprovals(context.userId!)).toEqual([{ toolName: assist, approvedAt: expect.any(String) }]);
    const freshExecutor = createExecutor(reloaded);
    await expect(freshExecutor.execute(assist, lightRequest, { ...context, sessionId: "later-chat", requestedBy: "agent" })).resolves.toMatchObject({ ok: true });
    expect(run).toHaveBeenCalledTimes(2);
    expect((await app.inject({ url: approvalsUrl, headers: other })).json().approvals).toEqual([]);

    const foreign = execute(assist, lightRequest, otherContext);
    const foreignRequest = manager.listPending(otherContext.sessionId)[0]!;
    expect(run).toHaveBeenCalledTimes(2);
    manager.reject(foreignRequest.id);
    await expect(foreign).resolves.toMatchObject({ ok: false });

    expect((await app.inject({ method: "DELETE", url: `${approvalsUrl}/${assist}`, headers })).json().approvals).toEqual([]);
    const afterRemoval = execute(assist, lightRequest);
    const [newRequest] = manager.listPending(context.sessionId);
    expect(newRequest?.toolName).toBe(assist);
    manager.reject(newRequest!.id);
    await expect(afterRemoval).resolves.toMatchObject({ ok: false });
  });

  it("keeps a once decision to one action and closes a pending request when the call ends", async () => {
    const call = execute(assist, lightRequest);
    const [original] = manager.listPending();
    await app.inject({ method: "POST", url: `/api/consent/${original!.id}/approve`, headers, payload: { scope: "once" } });
    await expect(call).resolves.toMatchObject({ ok: true });
    expect((await app.inject({ url: approvalsUrl, headers })).json().approvals).toEqual([]);

    const controller = new AbortController();
    const second = execute(assist, lightRequest, { ...context, signal: controller.signal });
    expect(manager.listPending()).toHaveLength(1);
    controller.abort();
    await expect(second).resolves.toMatchObject({ ok: false });
    expect(manager.listPending()).toEqual([]);
    expect(run).toHaveBeenCalledOnce();
  });

  it("adds known tools and clears only the authenticated account's approvals", async () => {
    expect((await app.inject({ url: approvalsUrl })).statusCode).toBe(401);
    for (const [toolName, token] of [[assist, headers], [callService, headers], [callService, other]] as const) {
      expect((await app.inject({ method: "POST", url: approvalsUrl, headers: token, payload: { toolName } })).statusCode).toBe(200);
    }
    expect((await app.inject({ method: "DELETE", url: approvalsUrl, headers })).json().approvals).toEqual([]);
    expect((await app.inject({ url: approvalsUrl, headers: other })).json().approvals).toEqual([
      { toolName: callService, approvedAt: expect.any(String) },
    ]);
    for (const toolName of ["*", "settings.update"]) {
      expect((await app.inject({ method: "POST", url: approvalsUrl, headers, payload: { toolName } })).statusCode).toBe(400);
    }
  });

  it("saves only the reviewed outgoing call and supports revocation", async () => {
    registry.register({ name: "email_send", description: "Send", tier: "standard", category: "network",
      source: "builtin", parameters: { type: "object", properties: {} }, execute: run });
    const agent: ToolContext = { ...context, requestedBy: "agent", personaAgentId: "captain", runtimeMode: "full-access" };
    const input = { to: "alex@example.test", body: "Ready" };
    const result = execute("email_send", input, agent, { suppressApprovalPrompt: true });
    const [request] = manager.listPending();
    expect(request).toMatchObject({ individualApproval: true, canApproveForever: true });
    expect(manager.approveForever(request!.id, otherContext.userId!)).toBe("unavailable");
    const decision = await app.inject({ method: "POST", url: `/api/consent/${request!.id}/approve`, headers, payload: { scope: "forever" } });
    expect(decision.statusCode).toBe(200);
    await expect(result).resolves.toMatchObject({ ok: true });
    const reloaded = new ConsentManager({ db: opened.db });
    const fresh = createExecutor(reloaded);
    const check = (args = input, ctx = agent) => fresh.execute("email_send", args, ctx, { dryRun: true });
    await expect(check()).resolves.toMatchObject({ data: { requiresConsent: false } });
    await expect(fresh.execute("email_send", input, agent)).resolves.toMatchObject({ ok: true });
    expect(run).toHaveBeenCalledTimes(2);
    for (const changed of [check({ ...input, body: "Changed" }), check({ ...input, to: "other@example.test" }),
      check(input, { ...agent, personaAgentId: "sir" }), check(input, { ...agent, sessionId: "other" })]) {
      await expect(changed).resolves.toMatchObject({ data: { requiresConsent: true } });
    }
    const key = reloaded.listToolApprovals(agent.userId!)[0]!.toolName;
    expect(key).toMatch(/^outgoing:email_send:[a-f0-9]{64}$/);
    expect((await app.inject({ method: "DELETE", url: `${approvalsUrl}/${encodeURIComponent(key)}`, headers })).statusCode).toBe(200);
    await expect(check()).resolves.toMatchObject({ data: { requiresConsent: true } });
  });

  it("requires a fresh decision for an elevated command even when ordinary commands are saved", async () => {
    expect((await app.inject({ method: "POST", url: approvalsUrl, headers, payload: { toolName: "terminal.run" } })).statusCode).toBe(200);
    const command = execute("terminal.run", { command: "pwd", elevated: true });
    const [request] = manager.listPending();
    expect(request?.canApproveForever).toBeUndefined();
    const decision = await app.inject({ method: "POST", url: `/api/consent/${request!.id}/approve`, headers, payload: { scope: "forever" } });
    expect(decision.statusCode).toBe(409);
    expect(run).not.toHaveBeenCalled();
    manager.reject(request!.id);
    await expect(command).resolves.toMatchObject({ ok: false });
  });
});
