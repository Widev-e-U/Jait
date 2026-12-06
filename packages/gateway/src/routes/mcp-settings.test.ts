import Fastify from "fastify";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { ProviderRegistry } from "../providers/registry.js";
import { ConsentAwareExecutor } from "../security/consent-executor.js";
import { ConsentManager } from "../security/consent-manager.js";
import { signAuthToken } from "../security/http-auth.js";
import { getProfile } from "../security/tool-profiles.js";
import { TrustEngine } from "../security/trust-engine.js";
import { SecretInputService } from "../services/secret-input.js";
import { SessionStateService } from "../services/session-state.js";
import { SessionService } from "../services/sessions.js";
import { UserService } from "../services/users.js";
import { ToolRegistry } from "../tools/registry.js";
import type { SettingsIntegrations } from "../tools/settings-integrations.js";
import { createSettingsTools } from "../tools/settings-tools.js";
import { registerMcpRoutes } from "./mcp-server.js";

const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
const projectRoot = process.cwd();
const cleanups: (() => unknown | Promise<unknown>)[] = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
});

async function setup(integrations?: SettingsIntegrations) {
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const userService = new UserService(db);
  const owner = userService.createUser("owner", "password123");
  const other = userService.createUser("other", "password123");
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const session = sessionService.create({ userId: owner.id, projectPath: projectRoot });
  const bearer = await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret);
  const otherBearer = await signAuthToken({ id: other.id, username: other.username }, config.jwtSecret);
  const secrets = new SecretInputService();
  const registry = new ToolRegistry();
  for (const tool of createSettingsTools(userService, registry, secrets, integrations)) registry.register(tool);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: getProfile("coding"), sessionApprovals: new Set(),
  });
  const app = Fastify();
  cleanups.push(() => app.close());
  registerMcpRoutes(app, {
    config, toolRegistry: registry, userService, sessionService, sessionState,
    toolExecutor: (name, input, context) => executor.execute(name, input, context),
  });
  const [_, signed] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
    userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "full-access",
  });
  const endpoint = signed!.url!;
  async function call(name: string, args = {}, headers: Record<string, string> = {}, url = endpoint) {
    return (await app.inject({
      method: "POST", url, headers,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
  }
  return { owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, secrets, consent, call, signed: signed!.headers! };
}

async function pending(consent: ConsentManager) {
  return vi.waitFor(() => {
    const request = consent.listPending()[0];
    expect(request).toBeDefined();
    return request!;
  });
}

describe("account settings through MCP", () => {
  it("requires ownership and gates writes on the trusted runtime mode", async () => {
    const { owner, other, userService, sessionService, session, sessionState, bearer, otherBearer, consent, call, signed } = await setup();
    expect(await call("settings_get")).toMatchObject({ result: { isError: true } });
    expect(await call("settings_update", { theme: "dark" })).toMatchObject({ result: { isError: true } });
    expect(await call("settings_update", { theme: "dark" }, { authorization: `Bearer ${otherBearer}` })).toMatchObject({ result: { isError: true } });
    expect(consent.pendingCount).toBe(0);

    // A caller-supplied full-access URL is not the mode selected by the gateway.
    const auth = { authorization: `Bearer ${bearer}` };
    const denied = call("settings_update", { theme: "dark" }, auth);
    const request = await pending(consent);
    expect(request.preview).toEqual({ theme: "dark" });
    expect(userService.getSettings(owner.id).theme).toBe("system");
    consent.reject(request.id);
    expect(await denied).toMatchObject({ result: { isError: true } });

    const approved = call("settings_update", { theme: "dark" }, auth);
    consent.approve((await pending(consent)).id);
    expect(await approved).toMatchObject({ result: { isError: false } });
    expect(userService.getSettings(owner.id).theme).toBe("dark");
    expect(userService.getSettings(other.id).theme).toBe("system");

    expect(await call("settings_update", { theme: "light" }, signed)).toMatchObject({ result: { isError: false } });
    expect(consent.pendingCount).toBe(0);
    expect(userService.getSettings(owner.id).theme).toBe("light");

    sessionState.set(session.id, { "chat.providerRuntimeMode": "supervised" });
    const oldGrant = call("settings_update", { theme: "system" }, signed);
    consent.reject((await pending(consent)).id);
    expect(await oldGrant).toMatchObject({ result: { isError: true } });

    // Switching a gateway-signed supervised session to Full access mid-turn
    // preserves the signed settings grant and honors the live Full access mode.
    const [, supervisedSigned] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
      userId: owner.id, sessionId: session.id, projectRoot, runtimeMode: "supervised",
    });
    sessionState.set(session.id, { "chat.providerRuntimeMode": "full-access" });
    expect(await call("settings_update", { theme: "dark" }, supervisedSigned!.headers!, supervisedSigned!.url!))
      .toMatchObject({ result: { isError: false } });
    expect(consent.pendingCount).toBe(0);
    expect(userService.getSettings(owner.id).theme).toBe("dark");
  });

  it("validates patches, preserves existing options and takes credentials through private input", async () => {
    const { owner, userService, secrets, call, signed } = await setup();
    userService.updateSettings(owner.id, { apiKeys: { OPENAI_API_KEY: "fixture-existing-key", OLD_OPTION: "preserved" } });
    expect(await call("settings_update", { theme: "dark", config: { OPENAI_API_KEY: "inline-key" } }, signed)).toMatchObject({ result: { isError: true } });
    expect(userService.getSettings(owner.id).theme).toBe("system");
    expect(await call("settings_update", { theme: "dark", config: { OPENAI_REALTIME_VOICE: "sage" }, backendInstances: [
      { id: "local", type: "ollama", name: "Local", baseUrl: "localhost:11434", model: "local-model" },
    ] }, signed)).toMatchObject({ result: { isError: false } });
    expect(userService.getSettings(owner.id)).toMatchObject({ theme: "dark", apiKeys: { OLD_OPTION: "preserved", OPENAI_REALTIME_VOICE: "sage" } });

    const entering = call("settings_update", { backendCredential: "local" }, signed);
    const secretPrompt = await vi.waitFor(() => {
      const prompt = secrets.listPending()[0];
      expect(prompt).toBeDefined();
      return prompt!;
    });
    secrets.submit(secretPrompt.id, "fixture-private-backend-key", owner.id);
    const updated = await entering;
    expect(updated).toMatchObject({ result: { isError: false } });
    expect(JSON.stringify(updated)).not.toContain("fixture-private-backend-key");
    const snapshot = JSON.stringify(await call("settings_get", {}, signed));
    expect(snapshot).toContain("hasCredential");
    expect(snapshot).toContain("OPENAI_API_KEY");
    expect(snapshot).not.toContain("fixture-private-backend-key");
    expect(snapshot).not.toContain("fixture-existing-key");
  });
  it("scopes integrations to their owners and keeps channel tokens private", async () => {
    const updateAccount = vi.fn();
    const getAccount = vi.fn();
    const setConfig = vi.fn();
    const { call, signed, owner, other, sessionService } = await setup({
      email: { getAccount, updateAccount, listAccounts: vi.fn().mockReturnValue([]) },
      getChannels: () => ({
        get: vi.fn().mockReturnValue({}), setConfig,
        list: vi.fn().mockReturnValue([{ id: "telegram", config: { token: "fixture-channel-token" } }]),
      }),
    });
    getAccount.mockImplementation((userId, id) => userId === owner.id && id === "mail-account" ? { id } : null);
    expect(await call("settings_update", { emailAccount: { id: "unknown", signature: "Example" } }, signed))
      .toMatchObject({ result: { isError: true } });
    expect(updateAccount).not.toHaveBeenCalled();
    const update = await call("settings_update", { emailAccount: { id: "mail-account", signature: "Example" } }, signed);
    expect(update).toMatchObject({ result: { isError: false } });
    const response = JSON.stringify(update);
    expect(response).toContain("/settings?tab=email&section=signature&accountId=mail-account");
    expect(response).toContain("View updated signature");
    expect(response).not.toContain("Example");
    expect(updateAccount).toHaveBeenCalledWith(owner.id, "mail-account", { signature: "Example" });

    const otherSession = sessionService.create({ userId: other.id, projectPath: projectRoot });
    const [, otherGrant] = new ProviderRegistry().buildJaitMcpServerRefs(config, undefined, {
      userId: other.id, sessionId: otherSession.id, projectRoot, runtimeMode: "full-access",
    });
    expect(await call("settings_update", { channel: { id: "telegram", enabled: true } }, otherGrant!.headers, otherGrant!.url))
      .toMatchObject({ result: { isError: true } });
    expect(setConfig).not.toHaveBeenCalled();
    expect(await call("settings_update", { channel: { id: "telegram", token: "inline-token" } }, signed))
      .toMatchObject({ result: { isError: true } });
    expect(await call("settings_update", { channel: { id: "telegram", enabled: true } }, signed))
      .toMatchObject({ result: { isError: false } });
    expect(setConfig).toHaveBeenLastCalledWith("telegram", { enabled: true });
    const snapshot = JSON.stringify(await call("settings_get", {}, signed));
    expect(snapshot).toContain("telegram");
    expect(snapshot).not.toContain("fixture-channel-token");
  });
});
