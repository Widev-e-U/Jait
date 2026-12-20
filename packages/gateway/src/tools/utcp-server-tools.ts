import { chmod, mkdir, readFile, rename, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import type { CallTemplate } from "@utcp/sdk";
import { getStateDirectory } from "../state-directory.js";
import type { ConsentManager } from "../security/consent-manager.js";
import type { UserService } from "../services/users.js";
import type { ToolContext, ToolDefinition } from "./contracts.js";
import { withConfigFileWrite } from "./mcp-server-tools.js";
import {
  assertUtcpUrlPolicy,
  assertValidUtcpManualConfig,
  UtcpManager,
  type UtcpManualConfig,
} from "./utcp-bridge.js";
import {
  assertNoPlaintextUtcpCredentials,
  assertSupportedUtcpAuth,
  UTCP_API_KEY_VARIABLE,
} from "./utcp-vault.js";

export function utcpConfigPath(): string {
  return join(getStateDirectory(), "utcp-manuals.json");
}

interface UtcpConfigFile {
  manuals: UtcpManualConfig[];
}

async function readUtcpManualConfigEntries(path: string): Promise<UtcpManualConfig[]> {
  try {
    const parsed = JSON.parse(await readFile(path, "utf8")) as Partial<UtcpConfigFile>;
    return Array.isArray(parsed.manuals) ? parsed.manuals : [];
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return [];
    throw error;
  }
}

export async function loadUtcpManualConfigs(path = utcpConfigPath()): Promise<UtcpManualConfig[]> {
  const manuals = await readUtcpManualConfigEntries(path);
  const valid: UtcpManualConfig[] = [];
  for (const config of manuals) {
    try {
      assertValidUtcpManualConfig(config);
      valid.push(config);
    } catch (error) {
      const id = (config as Partial<UtcpManualConfig> | null)?.id ?? "unknown";
      const message = error instanceof Error ? error.message : String(error);
      console.warn(`Skipping invalid UTCP manual config '${id}': ${message}`);
    }
  }
  return valid;
}

export async function saveUtcpManualConfigs(manuals: UtcpManualConfig[], path = utcpConfigPath()): Promise<void> {
  await mkdir(dirname(path), { recursive: true });
  const temporary = `${path}.${process.pid}.tmp`;
  await writeFile(temporary, `${JSON.stringify({ manuals } satisfies UtcpConfigFile, null, 2)}\n`, { mode: 0o600 });
  await chmod(temporary, 0o600);
  await rename(temporary, path);
}

export function slugifyUtcpManualId(name: string): string {
  return name.trim().toLowerCase().replace(/[^a-z0-9_]+/g, "_").replace(/^_+|_+$/g, "").slice(0, 64);
}

export interface UtcpAddManualInput {
  name: string;
  url?: string;
  callTemplate?: Record<string, unknown>;
  vaultKey?: string;
  vaultVariables?: Record<string, string>;
  apiKeyHeader?: string;
  apiKeyLocation?: "header" | "query" | "cookie";
  apiKeyPrefix?: string;
  allowPrivateNetwork?: boolean;
}

export interface UtcpServerToolDeps {
  manager: UtcpManager;
  users?: UserService;
  configPath?: string;
}

const HEADER_NAME = /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/;
const HTTP_METHODS = new Set(["GET", "POST", "PUT", "DELETE", "PATCH"]);

function validText(value: unknown, max = 128): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= max && value === value.trim() && !/\p{C}/u.test(value);
}

function managementError(context: ToolContext, users?: UserService): string | undefined {
  if (!context.userId || !context.sessionId) return "An authenticated Jait chat is required.";
  if (context.requestedBy === "mcp-client" && !context.settingsAccess) return "UTCP management requires an authenticated Jait settings context.";
  if (["scheduler", "workflow"].includes(context.requestedBy)) return "UTCP management requires an interactive owner decision.";
  if (users && (!users.findById(context.userId) || !users.isOwner(context.userId))) return "Only the Jait owner can manage UTCP manuals.";
  return undefined;
}

function apiKeyPlaceholder(): string {
  return "$" + "{" + UTCP_API_KEY_VARIABLE + "}";
}

function normalizeVaultVariables(input: UtcpAddManualInput): Record<string, string> {
  const variables: Record<string, string> = {};
  for (const [variable, vaultKey] of Object.entries(input.vaultVariables ?? {})) {
    if (!/^[a-zA-Z0-9_]+$/.test(variable) || !validText(vaultKey)) throw new Error("Invalid UTCP vault variable mapping");
    variables[variable] = vaultKey;
  }
  if (input.vaultKey !== undefined) {
    if (!validText(input.vaultKey)) throw new Error("Invalid Memory → Secrets key name");
    if (variables[UTCP_API_KEY_VARIABLE] && variables[UTCP_API_KEY_VARIABLE] !== input.vaultKey) {
      throw new Error(`Vault variable '${UTCP_API_KEY_VARIABLE}' is already mapped to another key`);
    }
    variables[UTCP_API_KEY_VARIABLE] = input.vaultKey;
  }
  return variables;
}

function shorthandAuth(input: UtcpAddManualInput): Record<string, unknown> {
  if (!input.vaultKey) throw new Error("vaultKey is required for API-key authentication");
  const header = input.apiKeyHeader ?? "X-API-Key";
  const prefix = input.apiKeyPrefix ?? "";
  if (!HEADER_NAME.test(header)) throw new Error("Invalid API-key header name");
  if (prefix.length > 64 || /[\r\n\0]/.test(prefix)) throw new Error("Invalid API-key prefix");
  const location = input.apiKeyLocation ?? "header";
  if (!['header', 'query', 'cookie'].includes(location)) throw new Error("Invalid API-key location");
  return {
    auth_type: "api_key",
    api_key: `${prefix}${apiKeyPlaceholder()}`,
    var_name: header,
    location,
  };
}

function normalizeCallTemplate(input: UtcpAddManualInput, id: string): { callTemplate: CallTemplate; applyApiKeyToTools: boolean } {
  const shorthand = Boolean(input.vaultKey || input.apiKeyHeader || input.apiKeyLocation || input.apiKeyPrefix);
  let template: Record<string, unknown>;
  if (input.callTemplate && input.url) throw new Error("Specify either url or callTemplate, not both");
  if (input.callTemplate) {
    template = structuredClone(input.callTemplate);
    if (template.call_template_type !== "http") throw new Error("This Jait integration supports UTCP HTTP call templates only");
    if (shorthand) {
      const auth = shorthandAuth(input);
      template.auth = auth;
      template.auth_tools = structuredClone(auth);
    }
  } else {
    if (!validText(input.url, 4096)) throw new Error("A UTCP manual or OpenAPI url is required");
    template = {
      call_template_type: "http",
      http_method: "GET",
      url: input.url,
    };
    if (shorthand) {
      const auth = shorthandAuth(input);
      template.auth = auth;
      template.auth_tools = structuredClone(auth);
    }
  }
  template.name = id;
  template.allowed_communication_protocols = ["http"];
  const method = String(template.http_method ?? "GET").toUpperCase();
  if (!HTTP_METHODS.has(method)) throw new Error("Unsupported UTCP HTTP method");
  template.http_method = method;
  if (typeof template.url !== "string") throw new Error("UTCP HTTP call template requires a url");
  assertNoPlaintextUtcpCredentials(template);
  assertSupportedUtcpAuth(template);
  assertUtcpUrlPolicy(template.url, { allowPrivateNetwork: input.allowPrivateNetwork, allowLoopback: true });
  return { callTemplate: template as CallTemplate, applyApiKeyToTools: shorthand };
}

function normalizeConfig(input: UtcpAddManualInput, context: ToolContext): UtcpManualConfig {
  if (!validText(input.name)) throw new Error("Manual name is required");
  const id = slugifyUtcpManualId(input.name);
  if (!id) throw new Error("Manual name must contain letters or digits");
  const vaultVariables = normalizeVaultVariables(input);
  const { callTemplate, applyApiKeyToTools } = normalizeCallTemplate(input, id);
  return {
    id,
    name: input.name,
    ownerId: context.userId!,
    callTemplate,
    vaultVariables,
    applyApiKeyToTools,
    allowPrivateNetwork: input.allowPrivateNetwork === true,
    enabled: true,
  };
}

function safeError(error: unknown): string {
  return (error instanceof Error ? error.message : String(error)).slice(0, 4000);
}

export function createUtcpAddManualTool(deps: UtcpServerToolDeps): ToolDefinition<UtcpAddManualInput> {
  return {
    name: "utcp.add_manual",
    displayName: "Add UTCP manual",
    description:
      "Connect a UTCP manual or an OpenAPI 2/3 document over HTTP(S). OpenAPI operations become reviewed external tools. " +
      "Use vaultKey for one API key stored in Memory → Secrets, or vaultVariables to map UTCP ${VARIABLE} placeholders to vault key names. " +
      "Never pass an API key value in this tool's arguments. Discovery does not publish tools until utcp.review_tools approves their definitions. " +
      "Only HTTP/OpenAPI transports are supported; private networks are opt-in with allowPrivateNetwork. " +
      "OpenAPI operations require operationId. OAuth2 client-credentials is unsupported because its token fetch bypasses Jait's guarded HTTP path.",
    tier: "standard",
    category: "gateway",
    source: "builtin",
    risk: "high",
    defaultConsentLevel: "dangerous",
    discovery: {
      aliases: ["add utcp", "connect utcp", "openapi tools", "register utcp manual"],
      capabilities: ["discover OpenAPI operations as consent-controlled Jait tools", "use Memory Secrets for UTCP API keys"],
      examples: ["connect this OpenAPI document with my vault API key", "add a UTCP manual from this HTTPS URL"],
    },
    parameters: {
      type: "object",
      required: ["name"],
      properties: {
        name: { type: "string", description: "Display name and unique manual ID." },
        url: { type: "string", description: "HTTPS URL serving a UTCP manual or OpenAPI JSON/YAML document; loopback HTTP is allowed for local development." },
        callTemplate: { type: "object", description: "Optional raw UTCP HTTP call template. Use placeholders such as ${API_KEY}, never literal credentials." },
        vaultKey: { type: "string", description: "Memory → Secrets key name for the shorthand API-key flow. A missing value is prompted privately and saved in the vault." },
        vaultVariables: { type: "object", description: "Map UTCP variable names to Memory → Secrets key names, for example {API_KEY: 'my-service'}." },
        apiKeyHeader: { type: "string", description: "API-key header/query/cookie name for the shorthand flow; defaults to X-API-Key." },
        apiKeyLocation: { type: "string", enum: ["header", "query", "cookie"], description: "Where the shorthand API key is sent." },
        apiKeyPrefix: { type: "string", description: "Optional prefix such as 'Bearer ' for the shorthand API key." },
        allowPrivateNetwork: { type: "boolean", description: "Explicitly allow private HTTPS targets. Loopback HTTP is separately allowed for local manuals." },
      },
    },
    async execute(input, context) {
      const denied = managementError(context, deps.users);
      if (denied) return { ok: false, message: denied };
      let config: UtcpManualConfig | undefined;
      try {
        config = normalizeConfig(input, context);
        const existing = deps.manager.getConfigs().find((item) => item.id === config!.id);
        if (existing && existing.ownerId !== context.userId) return { ok: false, message: "That UTCP manual ID belongs to another user" };
        const path = deps.configPath ?? utcpConfigPath();
        await withConfigFileWrite(path, async () => {
          const stored = await readUtcpManualConfigEntries(path);
          await saveUtcpManualConfigs([...stored.filter((item) => item?.id !== config!.id), config!], path);
        });
        deps.manager.removeManual(config.id);
        deps.manager.addManual(config);
        const connection = await deps.manager.connect(config.id, context);
        if (connection.status === "error") {
          return {
            ok: false,
            message: `Saved UTCP manual '${config.id}' but discovery failed: ${connection.error ?? "unknown error"}`,
            data: { id: config.id, saved: true, status: connection.status },
          };
        }
        return {
          ok: true,
          message: `Saved UTCP manual '${config.id}'. Review its discovered tool definitions with utcp.review_tools before use.`,
          data: { id: config.id, saved: true, status: connection.status, reviewRequired: true, toolCount: 0 },
        };
      } catch (error) {
        return { ok: false, message: safeError(error), data: config ? { id: config.id, saved: false } : undefined };
      }
    },
  };
}

export function createUtcpReviewToolsTool(
  deps: UtcpServerToolDeps & { consentManager: Pick<ConsentManager, "requestConsent"> },
): ToolDefinition<{ manualId: string }> {
  return {
    name: "utcp.review_tools",
    displayName: "Review UTCP tools",
    description: "Review and approve the current UTCP manual's tool names, descriptions, schemas, and HTTP call templates before Jait exposes them.",
    tier: "standard",
    category: "gateway",
    source: "builtin",
    risk: "high",
    defaultConsentLevel: "none",
    parameters: {
      type: "object",
      properties: { manualId: { type: "string", description: "Configured UTCP manual ID." } },
      required: ["manualId"],
    },
    async execute(input, context) {
      const denied = managementError(context, deps.users);
      if (denied) return { ok: false, message: denied };
      const config = deps.manager.getConfigs().find((item) => item.id === input.manualId && item.enabled !== false);
      if (!config || config.ownerId !== context.userId) return { ok: false, message: "UTCP manual is missing, disabled, or belongs to another user" };
      const connection = await deps.manager.connect(config.id, context);
      if (connection.status === "error") return { ok: false, message: `Could not load UTCP definitions: ${connection.error ?? "unknown error"}` };
      const digest = connection.pendingToolDigest;
      if (!digest) return { ok: true, message: "The current UTCP definitions are already approved" };
      const definitions = connection.manual?.tools ?? [];
      const decision = await deps.consentManager.requestConsent({
        actionId: context.actionId,
        toolName: "utcp.review_tools",
        sessionId: context.consentSessionId ?? context.sessionId,
        signal: context.signal,
        summary: `Review ${definitions.length} UTCP tool definition(s) for ${config.name}`,
        preview: { manualId: config.id, digest, definitions },
        risk: "high",
        policy: { consentLevel: "dangerous", description: "Publish the listed UTCP tool names, descriptions and schemas to agents.", knownTool: true, source: "profile" },
      });
      if (!decision.approved || decision.decidedVia === "auto" || context.signal?.aborted) {
        return { ok: false, message: "UTCP tool definitions were not approved" };
      }
      const current = await deps.manager.connect(config.id, context);
      if (current.pendingToolDigest !== digest || context.signal?.aborted) {
        return { ok: false, message: "UTCP definitions changed during review; review them again" };
      }
      const path = deps.configPath ?? utcpConfigPath();
      const saved = await withConfigFileWrite(path, async () => {
        if (!deps.manager.getConfigs().includes(config) || context.signal?.aborted) return false;
        const stored = await readUtcpManualConfigEntries(path);
        const existing = stored.find((item) => item?.id === config.id);
        if (!existing || JSON.stringify(existing) !== JSON.stringify(config) || context.signal?.aborted) return false;
        const reviewed = { ...config, approvedToolDigest: digest };
        await saveUtcpManualConfigs(stored.map((item) => item?.id === config.id ? reviewed : item), path);
        deps.manager.addManual(reviewed);
        return true;
      });
      if (!saved) return { ok: false, message: "UTCP configuration changed during review" };
      const approved = await deps.manager.connect(config.id, context);
      if (approved.status !== "connected" || approved.pendingToolDigest) {
        return { ok: false, message: "UTCP definitions could not be activated; reconnect and review any changes" };
      }
      return { ok: true, message: `Approved ${approved.tools.length} UTCP tool definition(s) for ${config.name}`, data: { id: config.id, toolCount: approved.tools.length } };
    },
  };
}

export function createUtcpRemoveManualTool(deps: UtcpServerToolDeps): ToolDefinition<{ manualId: string }> {
  return {
    name: "utcp.remove_manual",
    displayName: "Remove UTCP manual",
    description: "Remove a UTCP manual and unregister its external tools. Memory → Secrets entries are not deleted.",
    tier: "standard",
    category: "gateway",
    source: "builtin",
    risk: "high",
    defaultConsentLevel: "dangerous",
    parameters: {
      type: "object",
      properties: { manualId: { type: "string" } },
      required: ["manualId"],
    },
    async execute(input, context) {
      const denied = managementError(context, deps.users);
      if (denied) return { ok: false, message: denied };
      const config = deps.manager.getConfigs().find((item) => item.id === input.manualId);
      if (config && config.ownerId !== context.userId) return { ok: false, message: "UTCP manual not found" };
      const path = deps.configPath ?? utcpConfigPath();
      const result = await withConfigFileWrite(path, async () => {
        const stored = await readUtcpManualConfigEntries(path);
        const existing = stored.find((item) => item?.id === input.manualId);
        if (!existing && !config) return "missing";
        const ownerId = existing?.ownerId ?? config?.ownerId;
        if (ownerId ? ownerId !== context.userId : !deps.users?.isOwner(context.userId!)) return "forbidden";
        await saveUtcpManualConfigs(stored.filter((item) => item?.id !== input.manualId), path);
        return "removed";
      });
      if (result !== "removed") return { ok: false, message: "UTCP manual not found" };
      deps.manager.removeManual(input.manualId);
      return { ok: true, message: `Removed UTCP manual '${input.manualId}'`, data: { id: input.manualId } };
    },
  };
}

export function createUtcpListManualsTool(deps: UtcpServerToolDeps): ToolDefinition<Record<string, never>> {
  return {
    name: "utcp.list_manuals",
    displayName: "List UTCP manuals",
    description: "List the current user's UTCP manuals and their connection/review status without exposing credentials.",
    tier: "standard",
    category: "gateway",
    source: "builtin",
    risk: "low",
    defaultConsentLevel: "none",
    parameters: { type: "object", properties: {} },
    async execute(_input, context) {
      if (!context.userId) return { ok: false, message: "An authenticated Jait chat is required." };
      const statuses = new Map(deps.manager.getStatus().map((status) => [status.id, status]));
      const manuals = deps.manager.getConfigs().filter((config) => config.ownerId === context.userId).map((config) => ({
        ...(statuses.get(config.id) ?? { status: "disconnected", toolCount: 0, reviewRequired: false }),
        id: config.id,
        name: config.name,
        variables: Object.keys(config.vaultVariables),
        allowPrivateNetwork: config.allowPrivateNetwork === true,
        approved: Boolean(config.approvedToolDigest),
      }));
      return { ok: true, message: `Found ${manuals.length} UTCP manual(s)`, data: { manuals } };
    },
  };
}
