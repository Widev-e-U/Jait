import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { resolve } from "node:path";
import Fastify from "fastify";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { AppConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import type { McpServerRef } from "../providers/contracts.js";
import { registerMcpRoutes } from "../routes/mcp-server.js";
import { grantChatAttachmentAccess } from "../security/chat-attachment-access.js";
import { ProjectService } from "../services/projects.js";
import { SessionService } from "../services/sessions.js";
import { FileSystemSurfaceFactory } from "../surfaces/filesystem.js";
import { SurfaceRegistry } from "../surfaces/registry.js";
import { chatAttachmentPreview, createChatAttachmentTools } from "./chat-attachment-tools.js";
import type { ToolContext } from "./contracts.js";
import { ToolRegistry } from "./registry.js";

const artifacts = resolve(import.meta.dirname, "../../../../.jait/artifacts");
const secret = "chat-attachment-test-secret";
const binary = Buffer.from([0x50, 0x4b, 0x03, 0x04, 0, 0xff, 0x0d, 0x0a]);
const text = `date;kWh\r\n${"2026-01-01;0.0\r\n".repeat(65_000)}2026-12-31;7.25\r\n`;
const csv = { type: "attachment", name: "meter.csv", mimeType: "text/csv", data: Buffer.from(text).toString("base64") };
const archive = { type: "attachment", name: "../../backup.zip", mimeType: "application/zip", data: `data:application/zip;base64,${binary.toString("base64")}` };
const textKey = { messageId: "upload-one", index: 1 };
const archiveKey = { messageId: "upload-one", index: 2 };

let database: Awaited<ReturnType<typeof openDatabase>>;
let sessions: SessionService;
let registry: ToolRegistry;
let context: ToolContext;
let anotherChat: string;

beforeEach(async () => {
  database = await openDatabase(":memory:");
  migrateDatabase(database.sqlite);
  sessions = new SessionService(database.db);
  const chat = sessions.create({ userId: "owner" });
  anotherChat = sessions.create({ userId: "owner" }).id;
  context = { userId: "owner", sessionId: chat.id, actionId: "action", projectRoot: artifacts, requestedBy: "test" };
  const insert = database.sqlite.prepare("INSERT INTO messages (id, session_id, role, content, segments, created_at) VALUES (?, ?, ?, '', ?, ?)");
  insert.run(textKey.messageId, chat.id, "user", JSON.stringify([{ type: "text", text: "Please analyze" }, csv, archive]), "2026-11-01T00:00:00Z");
  insert.run("upload-two", chat.id, "user", JSON.stringify(["legacy string", { ...csv, data: Buffer.from("ab😀c\r\n").toString("base64") }]), "2026-11-02T00:00:00Z");
  insert.run("other-upload", anotherChat, "user", JSON.stringify([csv]), "2026-11-01T00:00:00Z");
  const surfaces = new SurfaceRegistry();
  surfaces.register(new FileSystemSurfaceFactory());
  registry = new ToolRegistry();
  for (const tool of createChatAttachmentTools(database.sqlite, surfaces, new ProjectService(database.db))) registry.register(tool);
});

afterEach(() => database.sqlite.close());

describe("chat attachments", () => {
  it("lists old uploads and finds data near the end of a megabyte-sized CSV", async () => {
    const list = await registry.get("chat.attachment.list")!.execute({}, context);
    expect(list).toMatchObject({ ok: true, data: { attachments: [
      { messageId: "upload-two", index: 1 }, { ...textKey, name: "meter.csv" }, { ...archiveKey, name: "../../backup.zip" },
    ] } });
    expect(JSON.stringify(list)).not.toContain(csv.data);
    const read = registry.get("chat.attachment.read")!;
    const query = "2026-12-31";
    expect(await read.execute({ ...textKey, query }, context)).toMatchObject({ ok: true, data: {
      content: "2026-12-31;7.25\r\n", offset: text.indexOf(query), size: text.length, nextOffset: null,
    } });
    expect(await read.execute({ ...textKey, limit: 10 }, context)).toMatchObject({ ok: true, data: { content: "date;kWh\r\n", nextOffset: 10 } });
    const small = { messageId: "upload-two", index: 1, limit: 3 };
    expect(await read.execute(small, context)).toMatchObject({ data: { content: "ab", nextOffset: 2 } });
    expect(await read.execute({ ...small, offset: 2 }, context)).toMatchObject({ data: { content: "😀c", nextOffset: 5 } });
    expect(chatAttachmentPreview(csv)).toContain("chat.attachment.read");
    expect(chatAttachmentPreview(csv)).not.toContain("[truncated]");
  });

  it("pages exact binary bytes and saves a safe, byte-identical local copy", async () => {
    const read = registry.get("chat.attachment.read")!;
    expect(await read.execute(archiveKey, context)).toMatchObject({ ok: false });
    expect(await read.execute({ ...archiveKey, encoding: "base64", limit: 4, offset: 4 }, context)).toMatchObject({ data: {
      content: binary.subarray(4).toString("base64"), offset: 4, size: binary.length, nextOffset: null,
    } });
    await mkdir(artifacts, { recursive: true });
    const projectRoot = await mkdtemp(resolve(artifacts, "chat-attachments-test-"));
    try {
      const save = registry.get("chat.attachment.save")!;
      expect(save.defaultConsentLevel).toBe("once");
      const result = await save.execute(archiveKey, { ...context, projectRoot });
      expect(result).toMatchObject({ ok: true, data: { size: binary.length, mimeType: "application/zip" } });
      const path = (result.data as { path: string }).path;
      expect(path).toContain(resolve(projectRoot, ".jait/artifacts/chat-attachments"));
      expect(path).toMatch(/\.zip$/);
      expect(await readFile(path)).toEqual(binary);
    } finally {
      await rm(projectRoot, { recursive: true, force: true });
    }
  });

  it("rejects other chats, other users and unbound MCP requests", async () => {
    const read = registry.get("chat.attachment.read")!;
    expect(await read.execute(textKey, { ...context, sessionId: anotherChat })).toMatchObject({ ok: false });
    expect(await read.execute(textKey, { ...context, userId: "other" })).toMatchObject({ ok: false });
    expect(await read.execute({ ...textKey, limit: 50_000 }, context)).toMatchObject({ ok: false });
    const app = Fastify();
    registerMcpRoutes(app, { toolRegistry: registry, sessionService: sessions,
      config: { host: "127.0.0.1", port: 3000, jwtSecret: secret } as AppConfig });
    const servers: McpServerRef[] = [{ name: "jait", transport: "http" }];
    grantChatAttachmentAccess(servers, secret, context.sessionId, "owner", context.projectRoot);
    const headers = servers[0]!.headers;
    const call = async (sessionId: string, projectRoot: string, authHeaders?: Record<string, string>) => {
      const query = new URLSearchParams({ sessionId, projectRoot, toolSet: "deferred" });
      return (await app.inject({ method: "POST", url: `/mcp?${query}`, headers: authHeaders,
        payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "chat_attachment_list", arguments: {} } },
      })).json();
    };
    try {
      expect((await call(context.sessionId, context.projectRoot)).result.isError).toBe(true);
      expect((await call(anotherChat, context.projectRoot, headers)).result.isError).toBe(true);
      expect((await call(context.sessionId, "/different-root", headers)).result.isError).toBe(true);
      const response = await call(context.sessionId, context.projectRoot, headers);
      expect(response.result.isError).toBe(false);
      expect(JSON.stringify(response.result)).toContain("meter.csv");
    } finally {
      await app.close();
    }
  });
});
