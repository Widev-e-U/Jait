import { randomUUID } from "node:crypto";
import { constants } from "node:fs";
import { link, lstat, open, realpath, rename, unlink, writeFile } from "node:fs/promises";
import { basename, dirname, isAbsolute, join } from "node:path";
import { PathGuard } from "../security/path-guard.js";
import type { SecretInputService } from "../services/secret-input.js";
import type { UserSecretService } from "../services/user-secrets.js";
import type { UserService } from "../services/users.js";
import type { ToolDefinition } from "./contracts.js";
import { mcpConfigPath, withConfigFileWrite } from "./mcp-server-tools.js";

const MAX_FILE_BYTES = 1024 * 1024;
const TOOL = "file.write_secret";
const SECRET_TYPE = "api-key";

interface SecretFileInput {
  path?: string;
  jsonPointer?: string;
  marker?: string;
  mcpServerId?: string;
  mcpHeader?: string;
  vaultKey: string;
}

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function jsonField(document: unknown, segments: string[]): (value: string) => string {
  let parent = document;
  for (const segment of segments.slice(0, -1)) {
    if (Array.isArray(parent) && /^(0|[1-9]\d*)$/.test(segment) && Object.hasOwn(parent, segment)) {
      parent = parent[Number(segment)];
    } else if (object(parent)) {
      if (!Object.hasOwn(parent, segment)) Object.defineProperty(parent, segment, { value: {}, enumerable: true });
      parent = parent[segment];
    } else {
      throw new Error("Invalid JSON parent");
    }
  }
  const key = segments.at(-1)!;
  if (!object(parent) || (Object.hasOwn(parent, key) && typeof parent[key] !== "string" && parent[key] !== null)) {
    throw new Error("Destination must be a JSON string field");
  }
  return (value) => {
    Object.defineProperty(parent, key, { value, enumerable: true, writable: true, configurable: true });
    return `${JSON.stringify(document, null, 2)}\n`;
  };
}

async function snapshot(path: string) {
  const info = await lstat(path, { bigint: true }).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (!info) return null;
  if (!info.isFile() || info.nlink !== 1n || info.size > MAX_FILE_BYTES) throw new Error("Unsupported destination");
  const fd = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const opened = await fd.stat({ bigint: true });
    if (!opened.isFile() || opened.ino !== info.ino || opened.dev !== info.dev || opened.ctimeNs !== info.ctimeNs) {
      throw new Error("Destination changed");
    }
    const buffer = Buffer.alloc(Number(info.size) + 1);
    const { bytesRead } = await fd.read(buffer, 0, buffer.length, 0);
    if (BigInt(bytesRead) !== info.size) throw new Error("Destination changed");
    return { text: new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(buffer.subarray(0, bytesRead)),
      version: `${info.dev}:${info.ino}:${info.ctimeNs}:${info.mtimeNs}` };
  } finally {
    await fd.close();
  }
}

function prepareEdit(input: SecretFileInput, before: Awaited<ReturnType<typeof snapshot>>) {
  if (input.mcpServerId) {
    const document: unknown = JSON.parse(before?.text ?? "");
    if (!object(document) || !Array.isArray(document.servers)) throw new Error("Invalid MCP configuration");
    const matches = document.servers.map((server, index) => ({ server, index }))
      .filter(({ server }) => object(server) && server.id === input.mcpServerId);
    if (matches.length !== 1) throw new Error("MCP server not found");
    const { server, index } = matches[0]!;
    if (server.transport !== "streamable-http") throw new Error("Unsupported MCP transport");
    const url = new URL(server.url);
    if (url.protocol !== "https:" || url.username || url.password || url.search || url.hash) throw new Error("Unsupported MCP URL");
    server.rejectHeaderRedirects = true;
    const header = Object.keys(server.headers ?? {}).find((key) => key.toLowerCase() === input.mcpHeader!.toLowerCase()) ?? input.mcpHeader!;
    return { destination: `${header} for ${input.mcpServerId} (${url.href})`,
      render: jsonField(document, ["servers", String(index), "headers", header]) };
  }
  if (input.jsonPointer) {
    const segments = input.jsonPointer.slice(1).split("/").map((part) => part.replace(/~1/g, "/").replace(/~0/g, "~"));
    return { destination: `JSON field ${input.jsonPointer}`, render: jsonField(JSON.parse(before?.text ?? "{}"), segments) };
  }
  if (input.marker) {
    const text = before?.text ?? "";
    const index = text.indexOf(input.marker);
    if (index < 0 || text.indexOf(input.marker, index + 1) >= 0) throw new Error("Expected a unique marker");
    return { destination: `text marker ${input.marker}`,
      render: (value: string) => text.slice(0, index) + value + text.slice(index + input.marker!.length) };
  }
  if (before) throw new Error("Specify a field or marker to edit an existing file");
  return { destination: "new file", render: (value: string) => value };
}

export function createSecretFileTool(secretInput: SecretInputService, vault: UserSecretService, users: UserService): ToolDefinition<SecretFileInput> {
  return {
    name: TOOL,
    displayName: "Write a private API key to a file",
    description:
      "Ask the user to enter an API key privately or approve a saved API key from Memory → Secrets, then write it " +
      "without exposing its value. Never ask for the key in chat or read back the destination. For an existing Jait " +
      "HTTPS MCP server that needs authentication, pass mcpServerId and mcpHeader. A successful write means the " +
      "credential was saved. The running gateway loads this file on restart, which interrupts active work. Get the " +
      "user's authorization before restarting, then verify the connection and try a safe read-only tool call. " +
      "For a project file, use a JSON pointer, an existing unique text marker, or no selector for a new key-only file.",
    tier: "standard", category: "filesystem", source: "builtin", risk: "high", defaultConsentLevel: "dangerous",
    discovery: { aliases: ["vault", "save API key to file", "secure secret input", "configure MCP API key", "authenticate MCP server"], capabilities: ["privately enter or use a saved API key to update a file"] },
    parameters: { type: "object", required: ["vaultKey"], properties: {
      vaultKey: { type: "string", description: "Non-secret name for the key in Memory, such as artificialanalysis." },
      path: { type: "string", description: "Destination inside the active gateway-local project." },
      jsonPointer: { type: "string", description: "JSON string field, for example /headers/x-api-key." },
      marker: { type: "string", description: "Unique existing non-secret text to replace literally with the key." },
      mcpServerId: { type: "string", description: "Existing Jait HTTPS MCP server ID." },
      mcpHeader: { type: "string", description: "HTTP header to update on that server." },
    } },
    async execute(input, context) {
      const userId = context.userId;
      if (!userId || !users.findById(userId) || (context.requestedBy === "mcp-client" && !context.settingsAccess)) {
        return { ok: false, message: "An authenticated Jait chat is required." };
      }
      if (process.platform !== "linux" || (context.executionNodeId && context.executionNodeId !== "gateway") || context.sandboxContainerName) {
        return { ok: false, message: "Private file writes currently require a local Linux gateway project." };
      }
      const validText = (text: unknown) => typeof text === "string" && text.length > 0 && text.length <= 512 && !/\p{C}/u.test(text);
      if (!validText(input.vaultKey) || input.vaultKey !== input.vaultKey.trim() ||
          [input.path, input.jsonPointer, input.marker, input.mcpServerId, input.mcpHeader].some((value) => value !== undefined && !validText(value)) ||
          (input.jsonPointer && (!input.jsonPointer.startsWith("/") || /~(?![01])/.test(input.jsonPointer) || input.marker)) ||
          (input.mcpServerId ? input.path || input.jsonPointer || input.marker || !input.mcpHeader || !/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(input.mcpHeader) || !users.isOwner(userId)
            : !input.path || input.mcpHeader || !isAbsolute(context.projectRoot))) {
        return { ok: false, message: "Specify a vault key name and one supported file destination." };
      }
      try {
        const path = input.mcpServerId ? mcpConfigPath() : new PathGuard({ projectRoot: context.projectRoot, deniedPaths: [".git"] }).validate(input.path!);
        const parent = dirname(path);
        if (await realpath(parent) !== parent) throw new Error("Symlinked directory");
        const directory = await open(parent, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW);
        try {
          const anchor = `/proc/self/fd/${directory.fd}`;
          if (await realpath(anchor) !== parent) throw new Error("Directory changed");
          const target = join(anchor, basename(path));
          const before = await snapshot(target);
          const edit = prepareEdit(input, before);
          const saved = vault.list(userId, SECRET_TYPE).find((item) => item.key === input.vaultKey);
          const signal = context.signal;
          if (signal?.aborted) return { ok: false, message: "Private file write cancelled." };
          const value = await secretInput.requestSecret({
            sessionId: context.consentSessionId ?? context.sessionId, userId,
            title: "Write an API key to a file", requestedBy: TOOL,
            prompt: `Destination: ${path}\n${edit.destination}. The key will be stored as plaintext in this file, with owner-only permissions.`,
            rememberable: true, rememberLabel: input.vaultKey, secretType: SECRET_TYPE, secretKey: input.vaultKey,
            savedSecretId: saved?.id, signal,
          });
          if (!value || signal?.aborted) return { ok: false, message: "No key was written." };
          if (value.length > 8192 || /[\x00-\x1f\x7f]/.test(value)) return { ok: false, message: "The API key must be a single line of up to 8192 characters." };
          const commit = async () => {
            if (signal?.aborted || await realpath(anchor) !== parent) throw new Error("Destination changed");
            const current = await snapshot(target);
            if (current?.version !== before?.version || current?.text !== before?.text) throw new Error("Destination changed");
            const temporary = join(anchor, `.jait-secret-${randomUUID()}`);
            const file = await open(temporary, "wx", 0o600);
            try {
              await writeFile(file, edit.render(value), "utf8");
              await file.sync();
              const latest = await snapshot(target);
              if (signal?.aborted || await realpath(anchor) !== parent || latest?.version !== before?.version) {
                throw new Error("Destination changed");
              }
              if (before) await rename(temporary, target);
              else await link(temporary, target);
            } finally {
              await file.close();
              await unlink(temporary).catch(() => undefined);
            }
          };
          await withConfigFileWrite(path, commit);
          return { ok: true, message: input.mcpServerId ? "Updated the MCP header in Jait’s configuration. Restart the gateway to apply it." : "Wrote the API key with owner-only permissions. Verify through the application consuming the file." };
        } finally {
          await directory.close();
        }
      } catch {
        // Parsing and I/O errors can include file contents. Never relay them.
        return { ok: false, message: "The private write failed. Check that the destination is a supported file in an existing directory, the field or marker is valid, and the file did not change while you approved the write." };
      }
    },
  };
}
