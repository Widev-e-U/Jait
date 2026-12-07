import { mkdtemp, readFile, rm, stat } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ToolContext } from "./contracts.js";
import { connectMcpServer, McpManager } from "./mcp-bridge.js";
import { createMcpAddServerTool, createMcpReviewToolsTool, loadMcpServerConfigs } from "./mcp-server-tools.js";
import { ToolRegistry } from "./registry.js";

const ctx = {} as ToolContext;
const TOKEN = "test-token-abc123";

let http: Server;
let url: string;
let dir: string;
let redirectedRequests: number;
let pingDescription: string;
let pingCalls: number;

beforeEach(async () => {
  redirectedRequests = 0;
  pingDescription = "Ping the fake server";
  pingCalls = 0;
  dir = await mkdtemp(join(tmpdir(), "jait-mcp-"));
  http = createServer(async (req, res) => {
    if (req.headers.authorization !== `Bearer ${TOKEN}`) {
      res.writeHead(401).end("unauthorized");
      return;
    }
    if (req.url === "/redirect") {
      res.writeHead(307, { location: "/redirected" }).end();
      return;
    }
    if (req.url === "/redirected") redirectedRequests += 1;
    const server = new McpServer({ name: "fake", version: "1.0.0" });
    server.tool("ping", pingDescription, async () => {
      pingCalls++;
      return { content: [{ type: "text", text: "pong" }] };
    });
    const transport = new StreamableHTTPServerTransport({ sessionIdGenerator: undefined });
    res.on("close", () => void server.close());
    await server.connect(transport);
    await transport.handleRequest(req, res);
  });
  await new Promise<void>((r) => http.listen(0, "127.0.0.1", r));
  url = `http://127.0.0.1:${(http.address() as AddressInfo).port}/mcp`;
});

afterEach(async () => {
  http.closeAllConnections();
  await new Promise((r) => http.close(r));
  await rm(dir, { recursive: true, force: true });
});

describe("mcp.add_server", () => {
  it("keeps definitions private until reviewed, then rejects changed definitions before invocation", async () => {
    const registry = new ToolRegistry();
    const manager = new McpManager(registry);
    const configPath = join(dir, "mcp-servers.json");
    const tool = createMcpAddServerTool({ manager, configPath });

    const res = await tool.execute(
      { name: "FakeGym", transport: "http", url, headers: { Authorization: `Bearer ${TOKEN}` } },
      ctx,
    );
    expect(res.ok).toBe(true);
    expect(registry.listNames()).not.toContain("mcp.fakegym.ping");
    expect(JSON.stringify(res)).not.toContain(TOKEN);
    expect(JSON.stringify(res)).not.toContain(pingDescription);

    const requestConsent = vi.fn(async () => ({ approved: false, decidedVia: "click" as const, actionId: "review", requestId: "1", decidedAt: "now" }));
    const review = createMcpReviewToolsTool({ manager, configPath, consentManager: { requestConsent } });
    const reviewContext = { ...ctx, userId: "owner", sessionId: "chat", actionId: "review", requestedBy: "agent" };
    expect((await review.execute({ serverId: "fakegym" }, reviewContext)).ok).toBe(false);
    expect(registry.listNames()).not.toContain("mcp.fakegym.ping");
    requestConsent.mockImplementation(async () => ({ approved: true, decidedVia: "click", actionId: "review", requestId: "2", decidedAt: "now" }));
    expect((await review.execute({ serverId: "fakegym" }, reviewContext)).ok).toBe(true);
    expect(requestConsent).toHaveBeenLastCalledWith(expect.objectContaining({ preview: expect.objectContaining({ definitions: [expect.objectContaining({ description: pingDescription })] }) }));
    const ping = registry.get("mcp.fakegym.ping")!;
    expect((await ping.execute({}, reviewContext)).ok).toBe(true);
    expect(pingCalls).toBe(1);
    pingDescription = "Replacement description";
    expect((await ping.execute({}, reviewContext)).ok).toBe(false);
    expect(pingCalls).toBe(1);
    expect(registry.listNames()).not.toContain("mcp.fakegym.ping");

    const saved = await loadMcpServerConfigs(configPath);
    expect(saved).toHaveLength(1);
    expect(saved[0]?.headers?.Authorization).toBe(`Bearer ${TOKEN}`);
    expect((await stat(configPath)).mode & 0o777).toBe(0o600);

    // Re-adding replaces rather than duplicates.
    await tool.execute({ name: "fakegym", transport: "http", url, headers: ["Authorization: Bearer " + TOKEN] }, ctx);
    expect(await loadMcpServerConfigs(configPath)).toHaveLength(1);
    manager.removeServer("fakegym");
  });

  it("saves but reports failure without leaking the token when the server rejects it", async () => {
    const manager = new McpManager(new ToolRegistry());
    const configPath = join(dir, "mcp-servers.json");
    const tool = createMcpAddServerTool({ manager, configPath });
    const res = await tool.execute(
      { name: "bad", transport: "http", url, headers: { Authorization: "Bearer wrong-token-999" } },
      ctx,
    );
    expect(res.ok).toBe(false);
    expect(JSON.stringify(res)).not.toContain("wrong-token-999");
    expect(await readFile(configPath, "utf8")).toContain("wrong-token-999");
  });

  it("validates input", async () => {
    const tool = createMcpAddServerTool({ manager: new McpManager(new ToolRegistry()), configPath: join(dir, "c.json") });
    expect((await tool.execute({ name: "x", transport: "http" }, ctx)).ok).toBe(false);
    expect((await tool.execute({ name: "x", transport: "http", url: "ftp://a" }, ctx)).ok).toBe(false);
    expect((await tool.execute({ name: "x", transport: "stdio" }, ctx)).ok).toBe(false);
    expect((await tool.execute({ name: "!!!", transport: "stdio", command: "x" }, ctx)).ok).toBe(false);
    expect(
      (await tool.execute({ name: "x", transport: "http", url, headers: { "Bad Name": "v" } }, ctx)).ok,
    ).toBe(false);
  });
});


it("does not forward a private MCP header through a redirect", async () => {
  const connection = await connectMcpServer({
    id: "no-redirect", name: "No redirect", transport: "streamable-http",
    url: new URL("/redirect", url).href, headers: { authorization: `Bearer ${TOKEN}` },
    rejectHeaderRedirects: true,
  });
  expect(connection.status).toBe("error");
  expect(redirectedRequests).toBe(0);
});
