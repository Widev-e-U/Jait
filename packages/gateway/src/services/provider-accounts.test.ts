import { ProviderUsageService } from "./provider-usage.js";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
  it("skips remote-device profiles and retries a failed profile whenever Refresh is pressed", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const root = mkdtempSync(join(tmpdir(), "jait-usage-refresh-")); roots.push(root);
    const usage = new ProviderUsageService(db);
    const service = new ProviderAccountService(db, new ProviderRegistry(), [
      { id: "opencode", name: "OpenCode", description: "Test", command: process.execPath },
      { id: "codex", name: "Codex", description: "Test", command: process.execPath },
      { id: "claude-code", name: "Claude Code", description: "Test", command: process.execPath },
    ], root, usage);
    try {
      const gateway = service.create("user-1", "opencode", "Gateway");
      // Remote devices record their own snapshots; refreshing must not report them as errors.
      service.create("user-1", "codex", "Windows", "windows");
      service.create("user-1", "claude-code", "Mac", "mac");
      service.connectOpenCodeGo(gateway.id, "user-1", "go-key");
      const window = { status: "ok", percent: 40, resetsAt: "2026-10-09T12:00:00Z" };
      const fetch = vi.fn()
        .mockResolvedValueOnce(new Response("unavailable", { status: 503 }))
        .mockResolvedValue(Response.json({ usage: { rolling: window, weekly: window, monthly: window } }));
      vi.stubGlobal("fetch", fetch);

      expect(await service.refreshUsage("user-1")).toEqual({ [gateway.id]: "OpenCode Go usage request failed (503)." });
      // Automatic refreshes back off after the failure...
      expect(await service.refreshUsage("user-1")).toEqual({ [gateway.id]: "OpenCode Go usage request failed (503)." });
      expect(fetch).toHaveBeenCalledTimes(1);
      // ...but the Refresh button asks the provider again instead of replaying the error.
      expect(await service.refreshUsage("user-1", { force: true })).toEqual({});
      expect(fetch).toHaveBeenCalledTimes(2);
      expect(usage.listForUser([gateway.id])).toHaveLength(3);
    } finally {
      sqlite.close();
    }
  });

  it.skipIf(process.platform === "win32")("refreshes Muse allowance through `muse usage --json` in the account home", async () => {
    const { db, sqlite } = await openDatabase(":memory:"); migrateDatabase(sqlite);
    const root = mkdtempSync(join(tmpdir(), "jait-muse-usage-")); roots.push(root);
    const bin = mkdtempSync(join(tmpdir(), "jait-muse-bin-")); roots.push(bin);
    const marker = join(root, "home.txt");
    writeFileSync(join(bin, "muse"), [
      "#!/bin/sh",
      "[ \"$1\" = \"usage\" ] && [ \"$2\" = \"--json\" ] || exit 9",
      "printf %s \"$HOME\" > \"$FAKE_MUSE_MARKER\"",
      "cat <<'JSON'",
      JSON.stringify({
        allowance: {
          asOfMs: 1796919149550,
          source: "mint",
          tier: "Muse Code High Usage",
          weekly: { resetsAtMs: 1797206400000, usedPercent: 25 },
          window: { resetsAtMs: 1796926258000, usedPercent: 40 },
        },
        hint: null,
        reason: null,
        schemaVersion: 1,
      }),
      "JSON",
      "",
    ].join("\n"));
    chmodSync(join(bin, "muse"), 0o755);
    const previousPath = process.env.PATH;
    const previousMarker = process.env.FAKE_MUSE_MARKER;
    process.env.PATH = `${bin}:${previousPath ?? ""}`;
    process.env.FAKE_MUSE_MARKER = marker;
    try {
      const usage = new ProviderUsageService(db);
      const service = new ProviderAccountService(db, new ProviderRegistry(), [
        { id: "muse-code", name: "Muse Code", description: "Test", command: process.execPath },
      ], root, usage);
      const own = service.create("user-1", "muse-code", "Privat");
      const other = service.create("user-2", "muse-code", "Other");

      expect(await service.refreshUsage("user-1")).toEqual({});
      expect(readFileSync(marker, "utf8")).toBe(join(root, own.id));
      const snapshots = usage.listForUser([own.id]);
      expect(snapshots).toHaveLength(2);
      expect(snapshots).toEqual(expect.arrayContaining([
        expect.objectContaining({ rateLimitType: "window", utilization: 0.4, planType: "Muse Code High Usage" }),
        expect.objectContaining({ rateLimitType: "seven_day", utilization: 0.25 }),
      ]));
      expect(usage.listForUser([other.id])).toEqual([]);
    } finally {
      process.env.PATH = previousPath;
      if (previousMarker === undefined) delete process.env.FAKE_MUSE_MARKER;
      else process.env.FAKE_MUSE_MARKER = previousMarker;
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

it("looks up configured provider types and rejects resets for unknown accounts", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    const service = new ProviderAccountService(db, new ProviderRegistry(), [
      { id: "opencode", name: "OpenCode", description: "Test", command: process.execPath },
    ], process.cwd());
    service.load();
    expect(await service.refreshTypes()).toEqual([service.getType("opencode")]);
    expect(service.getType("unknown")).toBeNull();
    await expect(service.consumeCodexResetCredit("missing", "owner", { idempotencyKey: "one" })).rejects.toThrow("not found");
  } finally { sqlite.close(); }
});

it("updates existing registered ACP accounts when refreshTypes loads a newer registry version", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  const root = mkdtempSync(join(tmpdir(), "jait-provider-refresh-"));
  roots.push(root);
  try {
    migrateDatabase(sqlite);
    const registry = new ProviderRegistry();
    let version = "3.2.8";
    const makeVibeDef = (ver: string) => ({
      id: "mistral-vibe",
      providerType: "mistral-vibe",
      name: "Mistral Vibe",
      description: `Mistral Vibe ${ver}`,
      command: process.execPath,
      args: ["/launcher.js", `spec-${ver}`],
      auth: "acp" as const,
      registry: { id: "mistral-vibe", version: ver, distribution: "binary" as const },
    });
    const loader = vi.fn(async () => [makeVibeDef(version)]);
    const service = new ProviderAccountService(db, registry, [makeVibeDef(version)], root, undefined, loader);
    const account = service.create("user-1", "mistral-vibe", "Work");
    const adapter = registry.get(account.id) as unknown as {
      info: { name: string; description: string };
      config: { args: string[]; env?: Record<string, string>; registry?: { version?: string } };
    };
    expect(adapter.config.args).toEqual(["/launcher.js", "spec-3.2.8"]);
    expect(adapter.config.registry?.version).toBe("3.2.8");
    expect(adapter.config.env?.HOME).toBe(join(root, account.id));

    version = "3.2.9";
    const types = await service.refreshTypes({ force: true });
    expect(loader).toHaveBeenCalledWith({ force: true });
    expect(types[0]?.version).toBe("3.2.9");
    expect(adapter.config.args).toEqual(["/launcher.js", "spec-3.2.9"]);
    expect(adapter.config.registry?.version).toBe("3.2.9");
    expect(adapter.config.env?.HOME).toBe(join(root, account.id));
    expect(adapter.info.name).toBe("Mistral Vibe: Work");
    expect(adapter.info.description).toBe("Mistral Vibe 3.2.9");
  } finally {
    sqlite.close();
  }
});
