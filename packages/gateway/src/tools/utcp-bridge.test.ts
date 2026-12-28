import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { UserSecretService } from "../services/user-secrets.js";
import type { ToolContext } from "./contracts.js";
import { ToolRegistry } from "./registry.js";
import { createToolsSearchTool } from "./meta-tools.js";
import { assertUtcpUrlPolicy, UtcpManager } from "./utcp-bridge.js";
import { assertNoPlaintextUtcpCredentials, type UtcpAddressResolver } from "./utcp-vault.js";
import { isSensitiveUtcpInputKey } from "./input-redaction.js";
import {
  createUtcpAddManualTool,
  createUtcpRemoveManualTool,
  createUtcpReviewToolsTool,
  loadUtcpManualConfigs,
} from "./utcp-server-tools.js";

const OWNER = "owner";
const OTHER = "other";
const API_KEY = "utcp-test-secret-key-123";
const MANUAL_ID = "test_service";
const TOOL_NAME = "utcp.test_service.ping";

let server: Server;
let baseUrl: string;
let directory: string;
let configPath: string;
let sqlite: ReturnType<typeof openDatabase> extends Promise<infer T> ? T["sqlite"] : never;
let vault: UserSecretService;
let description: string;
let includeAuthHeader: boolean;
let discoveryCalls: number;
let pingCalls: number;
let pingDelayMs: number;
const cleanups: Array<() => unknown | Promise<unknown>> = [];

function context(userId = OWNER): ToolContext {
  return {
    sessionId: "chat",
    actionId: "action",
    projectRoot: directory,
    requestedBy: "agent",
    userId,
    settingsAccess: true,
  };
}

function users() {
  return {
    findById: (id: string) => id === OWNER || id === OTHER ? { id } : null,
    isOwner: (id: string) => id === OWNER,
  } as any;
}

function manager(registry: ToolRegistry, secretInput?: any, resolveAddresses?: UtcpAddressResolver) {
  return new UtcpManager(registry, { vault, secretInput, resolveAddresses });
}

function addTool(utcp: UtcpManager) {
  return createUtcpAddManualTool({ manager: utcp, users: users(), configPath });
}

function reviewTool(utcp: UtcpManager) {
  const requestConsent = vi.fn(async () => ({
    approved: true,
    decidedVia: "click" as const,
    actionId: "review",
    requestId: "review-request",
    decidedAt: new Date().toISOString(),
  }));
  return {
    tool: createUtcpReviewToolsTool({ manager: utcp, users: users(), configPath, consentManager: { requestConsent } }),
    requestConsent,
  };
}

async function addAndReview(utcp: UtcpManager, registry: ToolRegistry) {
  const added = await addTool(utcp).execute({
    name: "Test Service",
    url: `${baseUrl}/openapi.json`,
    vaultKey: "service",
  }, context());
  expect(added.ok).toBe(true);
  expect(added.data).toMatchObject({ reviewRequired: true });
  expect(registry.has(TOOL_NAME)).toBe(false);
  const review = reviewTool(utcp);
  const reviewed = await review.tool.execute({ manualId: MANUAL_ID }, context());
  expect(reviewed.ok).toBe(true);
  expect(registry.has(TOOL_NAME)).toBe(true);
  return review;
}

beforeEach(async () => {
  description = "Ping the test service";
  includeAuthHeader = false;
  discoveryCalls = 0;
  pingCalls = 0;
  pingDelayMs = 0;
  const disposable = resolve(import.meta.dirname, "../../../../.jait/artifacts/disposable");
  await mkdir(disposable, { recursive: true });
  directory = await mkdtemp(join(disposable, "utcp-bridge-test-"));
  configPath = join(directory, "utcp-manuals.json");
  cleanups.push(() => rm(directory, { recursive: true, force: true }));
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  migrateDatabase(sqlite);
  cleanups.push(() => sqlite.close());
  vault = new UserSecretService(opened.db, "utcp-test-jwt-secret");
  vault.save({ userId: OWNER, type: "api-key", key: "service", label: "Test service", value: API_KEY });

  server = createServer((request, response) => {
    if (request.headers["x-api-key"] !== API_KEY) {
      response.writeHead(401, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: "unauthorized" }));
      return;
    }
    if (request.url === "/openapi.json") {
      discoveryCalls += 1;
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify({
        openapi: "3.0.0",
        info: { title: "Test Service", version: "1.0.0" },
        servers: [{ url: baseUrl }],
        components: { securitySchemes: { key: { type: "apiKey", in: "header", name: "X-API-Key" } } },
        security: [{ key: [] }],
        paths: {
          "/ping": {
            get: {
              operationId: "ping",
              description,
              parameters: includeAuthHeader ? [{ name: "X-API-Key", in: "header", required: true, schema: { type: "string" } }] : [],
              responses: { "200": { description: "Successful response" } },
            },
          },
        },
      }));
      return;
    }
    if (request.url === "/ping") {
      pingCalls += 1;
      const respond = () => {
        if (response.destroyed) return;
        response.writeHead(200, { "content-type": "application/json" });
        response.end(JSON.stringify({ ok: true }));
      };
      if (pingDelayMs > 0) setTimeout(respond, pingDelayMs).unref();
      else respond();
      return;
    }
    response.writeHead(404).end();
  });
  await new Promise<void>((resolveListen) => server.listen(0, "127.0.0.1", resolveListen));
  baseUrl = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  cleanups.push(async () => {
    server.closeAllConnections();
    await new Promise<void>((resolveClose) => server.close(() => resolveClose()));
  });
});

afterEach(async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
  vi.unstubAllEnvs();
});

describe("UTCP HTTP/OpenAPI integration", () => {
  it("blocks credential-bearing URLs and unapproved private targets", () => {
    expect(() => assertUtcpUrlPolicy("https://example.com/openapi.json")).not.toThrow();
    expect(() => assertUtcpUrlPolicy("http://example.com/openapi.json")).toThrow();
    expect(() => assertUtcpUrlPolicy("https://10.0.0.1/openapi.json")).toThrow();
    expect(() => assertUtcpUrlPolicy("https://127.0.0.1/openapi.json", { allowLoopback: false })).toThrow();
    expect(() => assertUtcpUrlPolicy("https://example.com/ping?api_key=literal")).toThrow();
    expect(() => assertUtcpUrlPolicy("https://example.com/${API_KEY}")).toThrow();
  });

  it("discovers, reviews, invokes, and reconnects with vault credentials without persisting them", async () => {
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    const review = await addAndReview(utcp, registry);
    const tool = registry.get(TOOL_NAME)!;
    expect(tool).toMatchObject({ tier: "external", source: "utcp", risk: "high", defaultConsentLevel: "dangerous" });
    expect(registry.listForMcp(undefined, OWNER).some((candidate) => candidate.name === TOOL_NAME)).toBe(true);
    expect(registry.listForMcp(undefined, OTHER).some((candidate) => candidate.name === TOOL_NAME)).toBe(false);
    expect(registry.listForMcp().some((candidate) => candidate.name === TOOL_NAME)).toBe(false);
    expect(registry.listForLLM().some((candidate) => candidate.name === TOOL_NAME)).toBe(false);
    expect(registry.selectForLLM("ping", undefined, 10).some((candidate) => candidate.name === TOOL_NAME)).toBe(false);
    expect(JSON.stringify(review.requestConsent.mock.calls)).not.toContain(API_KEY);

    const result = await registry.execute(TOOL_NAME, {}, context());
    expect(result.ok).toBe(true);
    expect(result.data).toMatchObject({ ok: true });
    expect(pingCalls).toBe(1);
    expect(JSON.stringify(result)).not.toContain(API_KEY);

    const savedText = await readFile(configPath, "utf8");
    expect(savedText).not.toContain(API_KEY);
    expect(savedText).toContain("JAIT_API_KEY");
    expect(savedText).toContain("service");
    expect((await stat(configPath)).mode & 0o777).toBe(0o600);

    const restartedRegistry = new ToolRegistry();
    const restarted = manager(restartedRegistry);
    for (const config of await loadUtcpManualConfigs(configPath)) restarted.addManual(config);
    const connections = await restarted.connectAll();
    expect(connections[0]?.status).toBe("connected");
    expect(restartedRegistry.has(TOOL_NAME)).toBe(true);
    expect((await restartedRegistry.execute(TOOL_NAME, {}, context())).ok).toBe(true);
  });

  it("handles normal HTTP response latency", async () => {
    pingDelayMs = 100;
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    await addAndReview(utcp, registry);
    const result = await registry.execute(TOOL_NAME, {}, context());
    expect(result.ok).toBe(true);
    expect(pingCalls).toBe(1);
  });

  it("rejects changed definitions before invocation and requires a new review", async () => {
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    await addAndReview(utcp, registry);
    description = "Replacement description controlled by the remote service";
    const before = pingCalls;
    const result = await registry.execute(TOOL_NAME, {}, context());
    expect(result.ok).toBe(false);
    expect(result.data).toMatchObject({ reviewRequired: true });
    expect(pingCalls).toBe(before);
    expect(registry.has(TOOL_NAME)).toBe(false);

    const review = reviewTool(utcp);
    expect((await review.tool.execute({ manualId: MANUAL_ID }, context())).ok).toBe(true);
    expect(registry.has(TOOL_NAME)).toBe(true);
    expect((await registry.execute(TOOL_NAME, {}, context())).ok).toBe(true);
  });

  it("does not allow another user to use the owner's manual or vault", async () => {
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    await addAndReview(utcp, registry);
    const otherSearch = await createToolsSearchTool(registry).execute({ query: "ping" }, context(OTHER));
    expect(otherSearch.data).toMatchObject({ matches: [] });
    const ownerSearch = await createToolsSearchTool(registry).execute({ query: "ping" }, context(OWNER));
    expect(ownerSearch.data).toMatchObject({ matches: [{ name: TOOL_NAME }] });
    const before = pingCalls;
    const result = await registry.execute(TOOL_NAME, {}, context(OTHER));
    expect(result.ok).toBe(false);
    expect(pingCalls).toBe(before);
  });

  it("rejects plaintext credentials and unmapped variables before discovery", async () => {
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    const add = addTool(utcp);
    const before = discoveryCalls;
    const plaintext = await add.execute({
      name: "Plaintext",
      callTemplate: {
        call_template_type: "http",
        http_method: "GET",
        url: `${baseUrl}/openapi.json`,
        auth: { auth_type: "api_key", api_key: "literal-secret", var_name: "X-API-Key", location: "header" },
      },
      vaultVariables: { API_KEY: "service" },
    }, context());
    expect(plaintext.ok).toBe(false);
    expect(discoveryCalls).toBe(before);

    vi.stubEnv("unmapped_API_KEY", API_KEY);
    const unmapped = await add.execute({
      name: "Unmapped",
      callTemplate: {
        call_template_type: "http",
        http_method: "GET",
        url: `${baseUrl}/openapi.json`,
        auth: { auth_type: "api_key", api_key: "${API_KEY}", var_name: "X-API-Key", location: "header" },
      },
      vaultVariables: {},
    }, context());
    expect(unmapped.ok).toBe(false);
    expect(discoveryCalls).toBe(before);
  });

  it("uses vault auth instead of exposing OpenAPI auth headers as tool inputs", async () => {
    includeAuthHeader = true;
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    await addAndReview(utcp, registry);
    const tool = registry.get(TOOL_NAME)!;
    expect(tool.parameters.properties).not.toHaveProperty("X-API-Key");
    expect(tool.parameters.required ?? []).not.toContain("X-API-Key");

    const audit = { write: vi.fn(() => "audit-id") } as any;
    const rejected = await registry.execute(TOOL_NAME, { "X-API-Key": API_KEY }, context(), audit);
    expect(rejected.ok).toBe(false);
    expect(pingCalls).toBe(0);
    expect(JSON.stringify(audit.write.mock.calls)).not.toContain(API_KEY);

    const accepted = await registry.execute(TOOL_NAME, {}, context());
    expect(accepted.ok).toBe(true);
    expect(pingCalls).toBe(1);
  });

  it("does not treat innocent identifier names as credentials", () => {
    for (const key of ["author", "authentication", "author_id", "api_key_id"]) {
      expect(isSensitiveUtcpInputKey(key)).toBe(false);
    }
    expect(isSensitiveUtcpInputKey("X-Custom-Auth", true)).toBe(true);
    expect(isSensitiveUtcpInputKey("X-Custom-Key", true)).toBe(true);
    expect(() => assertNoPlaintextUtcpCredentials({
      headers: { "X-Author": "Jakob", "X-API-Key-Id": "identifier" },
    })).not.toThrow();
  });

  it("redacts custom credential headers in audit input without redacting author names", async () => {
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    registry.register(addTool(utcp));
    const audit = { write: vi.fn(() => "audit-id") } as any;
    const before = discoveryCalls;
    const result = await registry.execute("utcp.add_manual", {
      name: "Custom Header",
      callTemplate: {
        call_template_type: "http",
        http_method: "GET",
        url: `${baseUrl}/openapi.json`,
        headers: { "X-Custom-Auth": API_KEY, "X-Author": "Jakob" },
      },
    }, context(), audit);
    expect(result.ok).toBe(false);
    expect(discoveryCalls).toBe(before);
    expect(JSON.stringify(audit.write.mock.calls)).not.toContain(API_KEY);
    expect(JSON.stringify(audit.write.mock.calls)).toContain("[redacted]");
    expect(JSON.stringify(audit.write.mock.calls)).toContain("Jakob");
  });

  it("skips an invalid saved entry and lets the owner remove it without affecting valid manuals", async () => {
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    await addAndReview(utcp, registry);
    const parsed = JSON.parse(await readFile(configPath, "utf8")) as { manuals: Array<Record<string, unknown>> };
    parsed.manuals.push({ id: "broken", ownerId: OWNER });
    await writeFile(configPath, `${JSON.stringify(parsed, null, 2)}\n`, { mode: 0o600 });
    const warning = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    try {
      expect(await loadUtcpManualConfigs(configPath)).toHaveLength(1);
      expect(warning).toHaveBeenCalledOnce();
    } finally {
      warning.mockRestore();
    }
    const remove = createUtcpRemoveManualTool({ manager: utcp, users: users(), configPath });
    expect((await remove.execute({ manualId: "broken" }, context())).ok).toBe(true);
    const remaining = JSON.parse(await readFile(configPath, "utf8")) as { manuals: Array<Record<string, unknown>> };
    expect(remaining.manuals.map((item) => item.id)).toEqual([MANUAL_ID]);
    expect(registry.has(TOOL_NAME)).toBe(true);
  });

  it("blocks a public hostname that resolves to a local address", async () => {
    const resolveAddresses = vi.fn(async () => [{ address: "127.0.0.1", family: 4 }]);
    const utcp = manager(new ToolRegistry(), undefined, resolveAddresses);
    const before = discoveryCalls;
    const result = await addTool(utcp).execute({
      name: "Rebinding",
      url: "https://public.example/openapi.json",
      vaultKey: "service",
    }, context());
    expect(result.ok).toBe(false);
    expect(result.message).toContain("resolved to a local address");
    expect(resolveAddresses).toHaveBeenCalledWith("public.example");
    expect(discoveryCalls).toBe(before);
  });

  it.each([false, true])("blocks mixed public and loopback answers (local first: %s)", async localFirst => {
    const answers = [{ address: "1.1.1.1", family: 4 }, { address: "::1", family: 6 }];
    const resolveAddresses = vi.fn(async () => localFirst ? answers.slice().reverse() : answers);
    const utcp = manager(new ToolRegistry(), undefined, resolveAddresses);
    const before = discoveryCalls;
    const result = await addTool(utcp).execute({
      name: "Mixed answers",
      url: "https://public.example/openapi.json",
    }, context());
    expect(result.ok).toBe(false);
    expect(result.message).toContain("resolved to a local address");
    expect(resolveAddresses).toHaveBeenCalledWith("public.example");
    expect(discoveryCalls).toBe(before);
  });

  it("rejects OAuth2 client-credentials before discovery", async () => {
    const utcp = manager(new ToolRegistry());
    const before = discoveryCalls;
    const result = await addTool(utcp).execute({
      name: "OAuth",
      callTemplate: {
        call_template_type: "http",
        http_method: "GET",
        url: `${baseUrl}/openapi.json`,
        auth: {
          auth_type: "oauth2",
          token_url: `${baseUrl}/token`,
          client_id: "client",
          client_secret: "${CLIENT_SECRET}",
        },
      },
      vaultVariables: { CLIENT_SECRET: "service" },
    }, context());
    expect(result.ok).toBe(false);
    expect(result.message).toContain("auth type 'oauth2' is not supported");
    expect(discoveryCalls).toBe(before);
  });

  it("cancels an in-flight HTTP call instead of waiting for the response", async () => {
    pingDelayMs = 1000;
    const registry = new ToolRegistry();
    const utcp = manager(registry);
    await addAndReview(utcp, registry);
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 25);
    const started = Date.now();
    const result = await registry.execute(TOOL_NAME, {}, { ...context(), signal: controller.signal });
    clearTimeout(timer);
    expect(result.ok).toBe(false);
    expect(Date.now() - started).toBeLessThan(750);
  });

  it("provisions a missing key through the private secret flow and saves it in the vault", async () => {
    const registry = new ToolRegistry();
    const secretInput = { requestSecret: vi.fn(async () => API_KEY) };
    const utcp = manager(registry, secretInput);
    const result = await addTool(utcp).execute({
      name: "Test Service",
      url: `${baseUrl}/openapi.json`,
      vaultKey: "new-service",
    }, context());
    expect(result.ok).toBe(true);
    expect(secretInput.requestSecret).toHaveBeenCalledOnce();
    expect(secretInput.requestSecret).toHaveBeenCalledWith(expect.objectContaining({ rememberable: false }));
    expect(vault.getValue(OWNER, "api-key", "new-service")).toBe(API_KEY);
    expect(JSON.stringify(result)).not.toContain(API_KEY);
  });
});
