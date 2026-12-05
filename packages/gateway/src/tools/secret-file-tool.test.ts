import { mkdir, mkdtemp, readFile, rm, stat, symlink, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import Fastify from "fastify";
import { afterEach, expect, it, vi } from "vitest";
import type { AppConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { registerSecretRoutes } from "../routes/secrets.js";
import { signAuthToken } from "../security/http-auth.js";
import { SecretInputService } from "../services/secret-input.js";
import { UserSecretService } from "../services/user-secrets.js";
import { UserService } from "../services/users.js";
import { createSecretFileTool } from "./secret-file-tool.js";

const cleanups: (() => unknown | Promise<unknown>)[] = [];
afterEach(async () => {
  vi.unstubAllEnvs();
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
});

async function setup() {
  const disposable = resolve(import.meta.dirname, "../../../../.jait/artifacts/disposable");
  await mkdir(disposable, { recursive: true });
  const projectRoot = await mkdtemp(join(disposable, "secret-file-test-"));
  cleanups.push(() => rm(projectRoot, { recursive: true, force: true }));
  const { db, sqlite } = await openDatabase(":memory:");
  cleanups.push(() => sqlite.close());
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const owner = users.createUser("owner", "password123");
  const other = users.createUser("other", "password123");
  const jwtSecret = "test-jwt-secret";
  const ownerToken = await signAuthToken({ id: owner.id, username: owner.username }, jwtSecret);
  const otherToken = await signAuthToken({ id: other.id, username: other.username }, jwtSecret);
  const secretInput = new SecretInputService({ defaultTimeoutMs: 2000 });
  const vault = new UserSecretService(db, jwtSecret);
  const app = Fastify();
  cleanups.push(() => app.close());
  registerSecretRoutes(app, { jwtSecret } as AppConfig, secretInput, vault);
  const tool = createSecretFileTool(secretInput, vault, users);
  const context = { projectRoot, userId: owner.id, sessionId: "chat", actionId: "action", requestedBy: "agent" };
  const pendingRequest = async () => {
    await vi.waitFor(() => expect(secretInput.listPending("chat", owner.id)).toHaveLength(1));
    return secretInput.listPending("chat", owner.id)[0]!;
  };
  const submit = (id: string, payload: object, bearer = ownerToken) => app.inject({
    method: "POST", url: `/api/secrets/requests/${id}/submit`, headers: { authorization: `Bearer ${bearer}` }, payload,
  });
  return { context, tool, pendingRequest, submit, otherToken, vault, secretInput };
}

it.runIf(process.platform === "linux")("writes new and saved keys through the private route without returning the value", async () => {
  const { context, tool, pendingRequest, submit, otherToken, vault } = await setup();
  const value = 'fake-api-key-with-"quotes"';
  const write = tool.execute({ path: "config.json", jsonPointer: "/auth/key", vaultKey: "analytics" }, context);
  const request = await pendingRequest();
  expect(JSON.stringify(request)).not.toContain(value);
  expect((await submit(request.id, { value, remember: true }, otherToken)).statusCode).toBe(404);
  expect((await submit(request.id, { value: "two\nlines", remember: true })).statusCode).toBe(400);
  expect(vault.list(context.userId)).toHaveLength(0);
  const response = await submit(request.id, { value, remember: true });
  expect(response.json()).toEqual({ ok: true });
  const result = await write;
  expect(result.ok).toBe(true);
  expect(JSON.stringify(result)).not.toContain(value);
  const filename = join(context.projectRoot, "config.json");
  expect(JSON.parse(await readFile(filename, "utf8"))).toEqual({ auth: { key: value } });
  expect((await stat(filename)).mode & 0o777).toBe(0o600);

  const reuse = tool.execute({ path: "key.txt", vaultKey: "analytics" }, context);
  const saved = await pendingRequest();
  expect(saved.savedSecretId).toBe(vault.list(context.userId)[0]?.id);
  expect((await submit(saved.id, { useSaved: true })).json()).toEqual({ ok: true });
  expect((await reuse).ok).toBe(true);
  expect(await readFile(join(context.projectRoot, "key.txt"), "utf8")).toBe(value);
});

it.runIf(process.platform === "linux")("rejects symlinks, escapes and files edited while the prompt was pending", async () => {
  const { context, tool, pendingRequest, submit, secretInput } = await setup();
  const filename = join(context.projectRoot, "config.json");
  await writeFile(filename, '{"key":"original"}');
  await symlink(filename, join(context.projectRoot, "link.json"));
  for (const path of ["link.json", "../escaped.json", ".git/config"]) {
    expect((await tool.execute({ path, jsonPointer: "/key", vaultKey: "analytics" }, context)).ok).toBe(false);
  }
  expect(secretInput.listPending()).toHaveLength(0);
  const write = tool.execute({ path: "config.json", jsonPointer: "/key", vaultKey: "analytics" }, context);
  const request = await pendingRequest();
  await writeFile(filename, '{"key":"edited"}');
  await submit(request.id, { value: "new-key" });
  expect((await write).ok).toBe(false);
  expect(await readFile(filename, "utf8")).toBe('{"key":"edited"}');
});

it.runIf(process.platform === "linux")("targets the requested MCP server and preserves the other configuration", async () => {
  const { context, tool, pendingRequest, submit } = await setup();
  vi.stubEnv("JAIT_STATE_DIR", context.projectRoot);
  const filename = join(context.projectRoot, "mcp-servers.json");
  const server = { id: "artificialanalysis", transport: "streamable-http", url: "https://mcp.artificialanalysis.ai/mcp" };
  const other = { id: "other", transport: "stdio", command: "example" };
  await writeFile(filename, JSON.stringify({ servers: [other, server] }));
  const write = tool.execute({ mcpServerId: server.id, mcpHeader: "x-api-key", vaultKey: "analytics" }, context);
  const request = await pendingRequest();
  expect(request.prompt).toContain(server.url);
  await submit(request.id, { value: "sample-key" });
  expect((await write).ok).toBe(true);
  expect(JSON.parse(await readFile(filename, "utf8"))).toEqual({ servers: [other, { ...server, rejectHeaderRedirects: true, headers: { "x-api-key": "sample-key" } }] });
});
