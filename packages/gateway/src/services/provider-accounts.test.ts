import { ProviderUsageService } from "./provider-usage.js";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { ProviderRegistry } from "../providers/registry.js";
import { ProviderAccountService } from "./provider-accounts.js";

const roots: string[] = [];

afterEach(() => {
  vi.unstubAllGlobals();
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});

describe("ProviderAccountService", () => {
  it("refreshes Go only with the owning user's isolated credentials", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const root = mkdtempSync(join(tmpdir(), "jait-go-usage-")); roots.push(root);
    const usage = new ProviderUsageService(db);
    const service = new ProviderAccountService(db, new ProviderRegistry(), [{ id: "opencode", name: "OpenCode", description: "Test", command: process.execPath }], root, usage);
    const own = service.create("user-1", "opencode", "Own");
    const other = service.create("user-2", "opencode", "Other");
    service.connectOpenCodeGo(own.id, "user-1", "own-key");
    service.connectOpenCodeGo(other.id, "user-2", "other-key");
    const window = { status: "ok", percent: 40, resetsAt: "2026-10-09T12:00:00Z" };
    const mock = vi.fn().mockResolvedValue(Response.json({ usage: { rolling: window, weekly: window, monthly: window } }));
    vi.stubGlobal("fetch", mock);
    expect(await service.refreshUsage("user-1")).toEqual({});
    expect(mock).toHaveBeenCalledTimes(1);
    expect(mock.mock.calls[0]?.[1].headers.Authorization).toBe("Bearer own-key");
    expect(usage.listForUser([own.id])).toHaveLength(3);
    expect(usage.listForUser([other.id])).toEqual([]);
    sqlite.close();
  });
  it("stores remote quotas by account and backs off only the rate-limited profile", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const root = mkdtempSync(join(tmpdir(), "jait-remote-usage-")); roots.push(root);
    const clock = vi.spyOn(Date, "now");
    const now = Date.now();
    clock.mockReturnValue(now);
    const usage = new ProviderUsageService(db);
    const service = new ProviderAccountService(db, new ProviderRegistry(), [
      { id: "claude-code", name: "Claude Code", description: "Test", command: process.execPath },
      { id: "codex", name: "Codex", description: "Test", command: process.execPath },
    ], root, usage);
    try {
      const windows = service.create("user-1", "codex", "Work", "windows");
      const mac = service.create("user-1", "claude-code", "Personal", "mac");
      const other = service.create("user-2", "codex", "Other", "windows");
      const readRemoteUsage = vi.fn(async (account: { id: string }): Promise<unknown> => account.id === windows.id
        ? { rateLimits: { planType: "prolite", primary: { usedPercent: 10, windowDurationMins: 10080, resetsAt: 2_000_000_000 } } }
        : { status: 429, retryAfter: "3600" });
      expect(await service.refreshUsage("user-1", { readRemoteUsage })).toEqual({ [mac.id]: expect.stringContaining("HTTP 429") });
      expect(readRemoteUsage.mock.calls.map(([account]) => account.id).sort()).toEqual([windows.id, mac.id].sort());
      expect(usage.listForUser([windows.id, mac.id, other.id])).toEqual([
        expect.objectContaining({ accountId: windows.id, windowDurationMins: 10080, utilization: 0.1 }),
      ]);
      clock.mockReturnValue(now + 31_000);
      await service.refreshUsage("user-1", { readRemoteUsage, force: true });
      expect(readRemoteUsage.mock.calls.slice(2).map(([account]) => account.id)).toEqual([windows.id]);
      clock.mockReturnValue(now + 3_600_000);
      const readAfterBackoff = vi.fn(async (account: { id: string }) => account.id === mac.id
        ? { status: 200, usage: { seven_day: { utilization: 25 } } }
        : readRemoteUsage(account));
      expect(await service.refreshUsage("user-1", { readRemoteUsage: readAfterBackoff })).toEqual({});
      expect(usage.listForUser([mac.id])).toEqual([
        expect.objectContaining({ accountId: mac.id, rateLimitType: "seven_day", utilization: 0.25 }),
      ]);
    } finally {
      clock.mockRestore();
      sqlite.close();
    }
  });

  it("creates isolated Codex adapters per user account", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const registry = new ProviderRegistry();
    const root = mkdtempSync(join(tmpdir(), "jait-provider-accounts-"));
    roots.push(root);
    const service = new ProviderAccountService(db, registry, [{
      id: "codex",
      name: "Codex",
      description: "Codex test provider",
      command: process.execPath,
      args: [],
    }], root);

    const personal = service.create("user-1", "codex", "Personal");
    const work = service.create("user-1", "codex", "Work");

    expect(personal.id).not.toBe(work.id);
    expect(service.list("user-1").map((account) => account.label).sort()).toEqual(["Personal", "Work"]);
    expect(registry.getForUser(personal.id, "user-1")?.providerType).toBe("codex");
    expect(registry.getForUser(personal.id, "user-2")).toBeUndefined();

    expect(registry.getForUser(personal.id, "user-1")?.info.name).toBe("Codex: Personal");
    await service.rename(work.id, "user-1", "Studio");
    expect(registry.getForUser(work.id, "user-1")?.info.name).toBe("Codex: Studio");

    const personalAdapter = registry.get(personal.id) as unknown as { config: { env?: Record<string, string> } };
    const workAdapter = registry.get(work.id) as unknown as { config: { env?: Record<string, string> } };
    expect(personalAdapter.config.env?.CODEX_HOME).toBe(join(root, personal.id));
    expect(workAdapter.config.env?.CODEX_HOME).toBe(join(root, work.id));
    expect(personalAdapter.config.env?.CODEX_HOME).not.toBe(workAdapter.config.env?.CODEX_HOME);
    expect(existsSync(join(root, personal.id))).toBe(true);

    sqlite.close();
  });

  it("creates isolated adapters for every login-capable ACP provider", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const registry = new ProviderRegistry();
    const root = mkdtempSync(join(tmpdir(), "jait-provider-accounts-"));
    roots.push(root);
    const service = new ProviderAccountService(db, registry, [
      {
        id: "codex",
        name: "Codex",
        description: "Codex test provider",
        command: process.execPath,
      },
      {
        id: "claude-code",
        name: "Claude Code",
        description: "Claude Code test provider",
        command: process.execPath,
      },
      {
        id: "local-acp",
        name: "Local ACP",
        description: "ACP provider without Jait-managed login",
        command: process.execPath,
        auth: false,
      },
    ], root);

    expect(service.listTypes()).toEqual([
      expect.objectContaining({ providerType: "codex", name: "Codex" }),
      expect.objectContaining({ providerType: "claude-code", name: "Claude Code" }),
    ]);

    const personal = service.create("user-1", "claude-code", "Personal");
    const work = service.create("user-1", "claude-code", "Work");
    const personalAdapter = registry.get(personal.id) as unknown as { config: { env?: Record<string, string> } };
    const workAdapter = registry.get(work.id) as unknown as { config: { env?: Record<string, string> } };

    expect(personalAdapter.config.env?.HOME).toBe(join(root, personal.id));
    expect(workAdapter.config.env?.HOME).toBe(join(root, work.id));
    expect(personalAdapter.config.env?.CLAUDE_CONFIG_DIR).not.toBe(workAdapter.config.env?.CLAUDE_CONFIG_DIR);
    expect(personalAdapter.config.env?.NPM_CONFIG_CACHE).toBe(workAdapter.config.env?.NPM_CONFIG_CACHE);
    expect(personalAdapter.config.env?.ANTHROPIC_API_KEY).toBe("");
    expect(() => service.create("user-1", "local-acp", "Local")).toThrow(
      "Provider accounts are not supported for local-acp",
    );

    sqlite.close();
  });

  it("removes only the selected account and credential directory", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const registry = new ProviderRegistry();
    const root = mkdtempSync(join(tmpdir(), "jait-provider-accounts-"));
    roots.push(root);
    const service = new ProviderAccountService(db, registry, [{
      id: "codex",
      name: "Codex",
      description: "Codex test provider",
      command: process.execPath,
    }], root);

    const first = service.create("user-1", "codex", "First");
    const second = service.create("user-1", "codex", "Second");
    expect(await service.delete(first.id, "user-2")).toBe(false);
    expect(await service.delete(first.id, "user-1")).toBe(true);

    expect(registry.get(first.id)).toBeUndefined();
    expect(existsSync(join(root, first.id))).toBe(false);
    expect(registry.get(second.id)).toBeDefined();
    expect(existsSync(join(root, second.id))).toBe(true);

    sqlite.close();
  });

  it("scopes remote accounts to one node without creating gateway credentials", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const registry = new ProviderRegistry();
    const root = mkdtempSync(join(tmpdir(), "jait-provider-accounts-"));
    roots.push(root);
    const service = new ProviderAccountService(db, registry, [{
      id: "codex",
      name: "Codex",
      description: "Codex test provider",
      command: process.execPath,
    }], root);

    const windows = service.create("user-1", "codex", "Work", "windows-node");
    const laptop = service.create("user-1", "codex", "Work", "laptop-node");

    expect(windows.nodeId).toBe("windows-node");
    expect(laptop.nodeId).toBe("laptop-node");
    expect(registry.get(windows.id)?.executionNodeId).toBe("windows-node");
    expect(existsSync(join(root, windows.id))).toBe(false);

    sqlite.close();
  });

  it("rejects duplicate labels and unknown account types", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const registry = new ProviderRegistry();
    const root = mkdtempSync(join(tmpdir(), "jait-provider-accounts-"));
    roots.push(root);
    const service = new ProviderAccountService(db, registry, [{
      id: "codex",
      name: "Codex",
      description: "Codex test provider",
      command: process.execPath,
    }], root);

    service.create("user-1", "codex", "Work");
    expect(() => service.create("user-1", "codex", "Work")).toThrow();
    expect(() => service.create("user-1", "claude-code", "Work")).toThrow(
      "Provider accounts are not supported for claude-code",
    );

    sqlite.close();
  });
});
