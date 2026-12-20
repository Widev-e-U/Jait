import { createHash } from "node:crypto";
import { BlockList, isIP } from "node:net";
import { AsyncLocalStorage } from "node:async_hooks";
import {
  CommunicationProtocol,
  UtcpClient,
  UtcpClientConfigSerializer,
  type CallTemplate,
  type Tool as UtcpTool,
  type UtcpManual,
} from "@utcp/sdk";
import type { SecretInputService } from "../services/secret-input.js";
import type { UserSecretService } from "../services/user-secrets.js";
import { SSRFGuard } from "../security/ssrf-guard.js";
import type { ToolContext, ToolDefinition, ToolParametersSchema, ToolResult } from "./contracts.js";
import type { ToolRegistry } from "./registry.js";
import { isSensitiveUtcpInputKey } from "./input-redaction.js";
import {
  JaitVaultVariableLoader,
  assertNoPlaintextUtcpCredentials,
  assertNoUtcpSecrets,
  assertSupportedUtcpAuth,
  missingUtcpVaultMappings,
  registerJaitVaultVariableLoader,
  scrubUtcpText,
  scrubUtcpValue,
  type UtcpAddressResolver,
} from "./utcp-vault.js";

const MAX_MANUAL_BYTES = 2_000_000;
const MAX_TOOLS = 1000;
const MAX_RESULT_CHARS = 30_000;

export interface UtcpManualConfig {
  id: string;
  name: string;
  ownerId: string;
  callTemplate: CallTemplate;
  /** UTCP variable name (or namespaced name) -> Memory → Secrets key name. */
  vaultVariables: Record<string, string>;
  /** Apply the shorthand API-key auth to every discovered HTTP operation. */
  applyApiKeyToTools?: boolean;
  allowPrivateNetwork?: boolean;
  enabled?: boolean;
  approvedToolDigest?: string;
}

export interface UtcpConnection {
  manualId: string;
  manualName: string;
  status: "connected" | "disconnected" | "error";
  tools: UtcpTool[];
  manual?: UtcpManual;
  digest?: string;
  pendingToolDigest?: string;
  error?: string;
}

export type UtcpClientFactory = (loader: JaitVaultVariableLoader) => Promise<UtcpClient>;

export interface UtcpManagerDeps {
  vault: UserSecretService;
  secretInput?: SecretInputService;
  clientFactory?: UtcpClientFactory;
  resolveAddresses?: UtcpAddressResolver;
}

interface OpenedManual {
  client: UtcpClient;
  loader: JaitVaultVariableLoader;
  manual: UtcpManual;
  digest: string;
}

interface UtcpLookupAddress {
  address: string;
  family: number;
}

interface UtcpHttpRequestConfig {
  url?: string;
  baseURL?: string;
  lookup?: unknown;
  proxy?: unknown;
  signal?: AbortSignal;
}

type UtcpLookupCallback = {
  (error: Error | null, addresses: UtcpLookupAddress[]): void;
  (error: Error | null, address: string, family: number): void;
};

const httpLoaderStorage = new AsyncLocalStorage<JaitVaultVariableLoader>();
const LOCAL_ADDRESSES = new BlockList();
LOCAL_ADDRESSES.addSubnet("127.0.0.0", 8, "ipv4");
LOCAL_ADDRESSES.addAddress("0.0.0.0", "ipv4");
LOCAL_ADDRESSES.addAddress("::1", "ipv6");
LOCAL_ADDRESSES.addAddress("::", "ipv6");
LOCAL_ADDRESSES.addSubnet("::ffff:127.0.0.0", 104, "ipv6");
LOCAL_ADDRESSES.addAddress("::ffff:0.0.0.0", "ipv6");

let httpPlugin: Promise<typeof import("@utcp/http")> | undefined;
let httpFactoryRegistered = false;

function isLocalAddress(address: string): boolean {
  const family = isIP(address);
  if (family === 4) return LOCAL_ADDRESSES.check(address, "ipv4");
  if (family === 6) return LOCAL_ADDRESSES.check(address, "ipv6");
  return false;
}

function normalizedHostname(hostname: string): string {
  return hostname.toLowerCase().replace(/^\[|\]$/g, "");
}

async function guardUtcpHttpRequest(
  config: UtcpHttpRequestConfig,
  loader: JaitVaultVariableLoader,
): Promise<UtcpHttpRequestConfig> {
  const signal = loader.abortSignal();
  if (signal?.aborted) throw new Error("UTCP operation was cancelled");
  const target = new URL(config.url ?? "", config.baseURL);
  const policy = loader.networkPolicy();
  assertUtcpUrlPolicy(target.toString(), policy);
  const hostname = normalizedHostname(target.hostname);
  const literalFamily = isIP(hostname);
  const addresses: UtcpLookupAddress[] = literalFamily
    ? [{ address: hostname, family: literalFamily }]
    : await loader.resolveAddresses(hostname);
  if (!addresses.length) throw new Error(`UTCP host '${hostname}' did not resolve to an address`);
  const literalLoopback = isLoopbackHostname(hostname);
  for (const entry of addresses) {
    const local = isLocalAddress(entry.address);
    if (literalLoopback) {
      if (!local) throw new Error(`UTCP loopback host '${hostname}' resolved to a non-loopback address`);
      continue;
    }
    if (local) throw new Error(`UTCP host '${hostname}' resolved to a local address`);
    const addressHost = entry.family === 6 ? `[${entry.address}]` : entry.address;
    new SSRFGuard({ allowPrivateHosts: policy.allowPrivateNetwork }).validate(`${target.protocol}//${addressHost}/`);
  }
  config.lookup = (lookedUpHost: string, options: { all?: boolean }, callback: UtcpLookupCallback): void => {
    if (normalizedHostname(lookedUpHost) !== hostname) {
      callback(new Error("UTCP DNS hostname changed during the request"), []);
      return;
    }
    if (options?.all) callback(null, addresses);
    else callback(null, addresses[0]!.address, addresses[0]!.family);
  };
  // Environment proxies would connect to an unvalidated host instead of the
  // pinned address above. UTCP requests always use a direct connection.
  config.proxy = false;
  if (signal) config.signal = signal;
  return config;
}

function guardUtcpHttpProtocol(protocol: unknown, loader: JaitVaultVariableLoader): void {
  if (!protocol || typeof protocol !== "object") throw new Error("Invalid UTCP HTTP protocol");
  const axios = Reflect.get(protocol, "_axiosInstance") as {
    interceptors?: { request?: { use?: (handler: (config: UtcpHttpRequestConfig) => Promise<UtcpHttpRequestConfig>) => unknown } };
  } | undefined;
  const request = axios?.interceptors?.request;
  if (!request || typeof request.use !== "function") throw new Error("Unsupported UTCP HTTP protocol shape");
  request.use((config) => guardUtcpHttpRequest(config, loader));
}

async function defaultClientFactory(loader: JaitVaultVariableLoader): Promise<UtcpClient> {
  registerJaitVaultVariableLoader();
  httpPlugin ??= import("@utcp/http");
  let plugin: typeof import("@utcp/http");
  try {
    plugin = await httpPlugin;
  } catch (error) {
    httpPlugin = undefined;
    throw error;
  }
  if (!httpFactoryRegistered) {
    // The SDK otherwise shares one HTTP protocol (including its auth token
    // cache) across every client in the process. Factories give each fresh
    // Jait client its own protocol and its own vault/abort/network context.
    CommunicationProtocol.communicationProtocolFactories.http = () => {
      const currentLoader = httpLoaderStorage.getStore();
      if (!currentLoader) throw new Error("UTCP HTTP clients must use Jait's vault-backed client factory");
      const protocol = new plugin.HttpCommunicationProtocol();
      guardUtcpHttpProtocol(protocol, currentLoader);
      return protocol;
    };
    httpFactoryRegistered = true;
  }
  const config = new UtcpClientConfigSerializer().validateDict({ load_variables_from: [loader] });
  return httpLoaderStorage.run(loader, () => UtcpClient.create(process.cwd(), config));
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function safeError(error: unknown, loader?: JaitVaultVariableLoader): Error {
  const text = loader ? scrubUtcpText(errorText(error), loader) : errorText(error);
  return new Error(text.slice(0, 4000) || "UTCP operation failed");
}

function isLoopbackHostname(hostname: string): boolean {
  const host = normalizedHostname(hostname);
  return host === "localhost" || host.endsWith(".localhost") || isLocalAddress(host);
}

function isLoopbackUrl(rawUrl: string): boolean {
  try {
    return isLoopbackHostname(new URL(rawUrl).hostname);
  } catch {
    return false;
  }
}

/** Validate literal URL hosts while allowing OpenAPI path placeholders. */
export function assertUtcpUrlPolicy(
  rawUrl: string,
  options: { allowPrivateNetwork?: boolean; allowLoopback?: boolean } = {},
): void {
  if (rawUrl.length > 4096 || /[\r\n\0]/.test(rawUrl)) throw new Error("Invalid UTCP URL");
  const authority = rawUrl.match(/^https?:\/\/([^/?#]+)/i)?.[1] ?? "";
  if (/[$>{]/.test(authority)) throw new Error("UTCP URL hosts must be literal, not variable-driven");
  const candidate = rawUrl.replace(/\$\{[^}]+\}|\{[^}]+\}|\$[a-zA-Z0-9_]+/g, "x");
  let parsed: URL;
  try {
    parsed = new URL(candidate);
  } catch {
    throw new Error("Invalid UTCP URL");
  }
  if (parsed.username || parsed.password) throw new Error("Credentials in UTCP URLs are not allowed");
  for (const match of rawUrl.matchAll(/\$\{([a-zA-Z0-9_]+)\}|\$([a-zA-Z0-9_]+)/g)) {
    if (isSensitiveUtcpInputKey(match[1] ?? match[2]!)) {
      throw new Error("Sensitive UTCP variables must use the auth template instead of URL substitution");
    }
  }
  for (const key of parsed.searchParams.keys()) {
    if (isSensitiveUtcpInputKey(key)) throw new Error("Sensitive credentials are not allowed in UTCP URL query strings");
  }
  const loopback = isLoopbackHostname(parsed.hostname);
  if (loopback && options.allowLoopback === false) {
    throw new Error("A remote UTCP manual cannot direct calls to loopback");
  }
  if (parsed.protocol !== "https:" && !(parsed.protocol === "http:" && loopback)) {
    throw new Error("UTCP URLs must use HTTPS, or HTTP only on an explicit loopback address");
  }
  if (!loopback && !options.allowPrivateNetwork) {
    // This is the literal-address precheck. The HTTP request guard also
    // resolves and pins every hostname, including each SDK-handled redirect.
    new SSRFGuard().validate(parsed.toString());
  }
}

function validateTemplateUrls(template: unknown, config: UtcpManualConfig, discovery = false): void {
  const allowLoopback = discovery || isLoopbackUrl(String(config.callTemplate.url ?? ""));
  const visit = (value: unknown, depth = 0): void => {
    if (depth > 32) throw new Error("UTCP template is nested too deeply");
    if (Array.isArray(value)) {
      for (const item of value) visit(item, depth + 1);
      return;
    }
    if (!value || typeof value !== "object") return;
    for (const [childKey, child] of Object.entries(value)) {
      const normalized = childKey.toLowerCase().replace(/-/g, "_");
      if (["url", "token_url", "base_url", "uri"].includes(normalized) && typeof child === "string" && /^https?:\/\//i.test(child)) {
        assertUtcpUrlPolicy(child, { allowPrivateNetwork: config.allowPrivateNetwork, allowLoopback });
      }
      visit(child, depth + 1);
    }
  };
  visit(template, 0);
}

function canonicalize(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonicalize);
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value as Record<string, unknown>)
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([key, item]) => [key, canonicalize(item)]));
  }
  return value;
}

export function digestUtcpTools(tools: UtcpTool[]): string {
  const sorted = [...tools].sort((left, right) => left.name.localeCompare(right.name));
  return createHash("sha256").update(JSON.stringify(canonicalize(sorted))).digest("hex");
}

export function assertValidUtcpManualConfig(config: UtcpManualConfig): void {
  if (!config || !config.id || !config.ownerId || !config.callTemplate || !config.vaultVariables) {
    throw new Error("Invalid UTCP manual configuration");
  }
  if (config.callTemplate.call_template_type !== "http" || config.callTemplate.name !== config.id) {
    throw new Error("UTCP configuration must use a named HTTP call template");
  }
  const allowed = config.callTemplate.allowed_communication_protocols;
  if (allowed !== undefined && (allowed.length !== 1 || allowed[0] !== "http")) {
    throw new Error("UTCP configuration allows an unsupported transport");
  }
  assertNoPlaintextUtcpCredentials(config.callTemplate);
  assertSupportedUtcpAuth(config.callTemplate);
  validateTemplateUrls(config.callTemplate, config, true);
}

function sanitizeSensitiveHeaders(manual: UtcpManual): void {
  for (const tool of manual.tools) {
    const template = tool.tool_call_template;
    const fields = Array.isArray(template.header_fields) ? template.header_fields.filter((field): field is string => typeof field === "string") : [];
    const sensitive = fields.filter((field) => isSensitiveUtcpInputKey(field, true));
    if (!sensitive.length) continue;
    if (!template.auth) throw new Error(`UTCP tool '${tool.name}' requires a sensitive header without vault-backed auth`);
    const removed = new Set(sensitive.map((field) => field.toLowerCase()));
    const remaining = fields.filter((field) => !removed.has(field.toLowerCase()));
    if (remaining.length) template.header_fields = remaining;
    else delete template.header_fields;
    const properties = tool.inputs.properties;
    if (properties && typeof properties === "object") {
      for (const key of Object.keys(properties)) {
        if (removed.has(key.toLowerCase())) delete properties[key];
      }
    }
    if (Array.isArray(tool.inputs.required)) {
      tool.inputs.required = tool.inputs.required.filter((field) => !removed.has(field.toLowerCase()));
    }
  }
}

function validateManual(config: UtcpManualConfig, manual: UtcpManual, loader: JaitVaultVariableLoader): void {
  if (JSON.stringify(manual).length > MAX_MANUAL_BYTES) throw new Error("UTCP manual is too large");
  if (!Array.isArray(manual.tools) || manual.tools.length > MAX_TOOLS) throw new Error("UTCP manual has an invalid tool count");
  if (manual.tools.length === 0) throw new Error("UTCP manual did not contain any HTTP tools");
  const names = new Set<string>();
  for (const tool of manual.tools) {
    if (!tool.name || names.has(tool.name)) throw new Error("UTCP manual contains duplicate or empty tool names");
    names.add(tool.name);
    if (tool.tool_call_template?.call_template_type !== "http") {
      throw new Error(`UTCP transport '${String(tool.tool_call_template?.call_template_type)}' is not supported; this integration supports HTTP/OpenAPI only`);
    }
    if (!tool.inputs || typeof tool.inputs !== "object" || Array.isArray(tool.inputs)) {
      throw new Error(`UTCP tool '${tool.name}' has an invalid input schema`);
    }
    assertNoPlaintextUtcpCredentials(tool.tool_call_template);
    assertSupportedUtcpAuth(tool.tool_call_template);
    validateTemplateUrls(tool.tool_call_template, config);
  }
  assertNoPlaintextUtcpCredentials(config.callTemplate);
  assertSupportedUtcpAuth(config.callTemplate);
  validateTemplateUrls(config.callTemplate, config, true);
  const missing = missingUtcpVaultMappings({
    template: config.callTemplate,
    tools: manual.tools.map((tool) => tool.tool_call_template),
  }, loader);
  if (missing.length) {
    throw new Error(`Missing Jait vault mapping for UTCP variable(s): ${missing.join(", ")}`);
  }
  assertNoUtcpSecrets(manual, loader);
}

function applyShorthandAuth(config: UtcpManualConfig, manual: UtcpManual): void {
  if (!config.applyApiKeyToTools) return;
  const auth = config.callTemplate.auth_tools ?? config.callTemplate.auth;
  if (!auth) throw new Error("API-key shorthand requires an auth template");
  for (const tool of manual.tools) {
    tool.tool_call_template.auth = structuredClone(auth);
  }
}

async function closeOpened(opened: OpenedManual, manualName: string): Promise<void> {
  try {
    await opened.client.config.tool_repository.removeManual(manualName);
  } catch {
    // The client is discarded below even if repository cleanup fails.
  }
  try {
    opened.client.config.variables = {};
    opened.client.config.load_variables_from = null;
  } catch {
    // Older SDK shapes may expose readonly config fields; close still drops them.
  }
  try {
    await opened.client.close();
  } catch {
    // Preserve the operation's result rather than masking it with cleanup.
  }
  opened.loader.clear();
}

export class UtcpManager {
  private readonly configs = new Map<string, UtcpManualConfig>();
  private readonly connections = new Map<string, UtcpConnection>();
  private readonly pending = new Map<string, symbol>();
  private readonly clientFactory: UtcpClientFactory;

  constructor(private readonly registry: ToolRegistry, private readonly deps: UtcpManagerDeps) {
    this.clientFactory = deps.clientFactory ?? defaultClientFactory;
  }

  addManual(config: UtcpManualConfig): void {
    this.configs.set(config.id, config);
  }

  removeManual(manualId: string): void {
    this.pending.delete(manualId);
    unregisterUtcpTools(this.registry, manualId);
    this.configs.delete(manualId);
    this.connections.delete(manualId);
  }

  getConfigs(): UtcpManualConfig[] {
    return [...this.configs.values()];
  }

  getConnection(manualId: string): UtcpConnection | undefined {
    return this.connections.get(manualId);
  }

  getStatus(): Array<{ id: string; name: string; status: UtcpConnection["status"]; toolCount: number; reviewRequired: boolean; error?: string }> {
    return this.getConfigs().map((config) => {
      const connection = this.connections.get(config.id);
      const reviewRequired = Boolean(connection?.pendingToolDigest);
      return {
        id: config.id,
        name: config.name,
        status: connection?.status ?? "disconnected",
        toolCount: reviewRequired ? 0 : connection?.tools.length ?? 0,
        reviewRequired,
        error: reviewRequired ? "Tool definitions require review" : connection?.error,
      };
    });
  }

  private assertOwner(config: UtcpManualConfig, context: ToolContext): void {
    if (!context.userId || context.userId !== config.ownerId) {
      throw new Error("This UTCP manual belongs to a different Jait user");
    }
    if (context.requestedBy === "mcp-client" && !context.settingsAccess) {
      throw new Error("UTCP vault access requires an authenticated Jait settings context");
    }
  }

  private async openManual(config: UtcpManualConfig, context?: ToolContext): Promise<OpenedManual> {
    if (context) this.assertOwner(config, context);
    assertValidUtcpManualConfig(config);
    const userId = context?.userId ?? config.ownerId;
    const loader = new JaitVaultVariableLoader({
      userId,
      manualName: String(config.callTemplate.name ?? config.id),
      variables: config.vaultVariables,
      vault: this.deps.vault,
      secretInput: this.deps.secretInput,
      context,
      allowPrompt: Boolean(context),
      allowPrivateNetwork: config.allowPrivateNetwork === true,
      allowLoopback: isLoopbackUrl(String(config.callTemplate.url ?? "")),
      resolveAddresses: this.deps.resolveAddresses,
    });
    let client: UtcpClient | undefined;
    try {
      client = await this.clientFactory(loader);
      const registration = await client.registerManual(structuredClone(config.callTemplate));
      if (!registration.success) {
        throw new Error(registration.errors.join("; ") || "UTCP manual discovery failed");
      }
      const manual = scrubUtcpValue(registration.manual, loader, "placeholder");
      applyShorthandAuth(config, manual);
      sanitizeSensitiveHeaders(manual);
      validateManual(config, manual, loader);
      return { client, loader, manual, digest: digestUtcpTools(manual.tools) };
    } catch (error) {
      const safe = safeError(error, loader);
      if (client) {
        await closeOpened({ client, loader, manual: { utcp_version: "", manual_version: "", tools: [] }, digest: "" }, String(config.callTemplate.name ?? config.id));
      } else {
        loader.clear();
      }
      throw safe;
    }
  }

  async connect(manualId: string, context?: ToolContext): Promise<UtcpConnection> {
    const config = this.configs.get(manualId);
    if (!config) {
      return { manualId, manualName: manualId, status: "error", tools: [], error: `No config found for UTCP manual '${manualId}'` };
    }
    if (context) this.assertOwner(config, context);
    const attempt = Symbol(manualId);
    this.pending.set(manualId, attempt);
    unregisterUtcpTools(this.registry, manualId);
    this.connections.delete(manualId);
    try {
      const opened = await this.openManual(config, context);
      try {
        if (this.pending.get(manualId) !== attempt || this.configs.get(manualId) !== config) {
          return { manualId, manualName: config.name, status: "disconnected", tools: [] };
        }
        const base: UtcpConnection = {
          manualId,
          manualName: config.name,
          status: "connected",
          tools: opened.manual.tools,
          manual: opened.manual,
          digest: opened.digest,
        };
        if (config.approvedToolDigest && config.approvedToolDigest === opened.digest) {
          registerUtcpTools(this.registry, this, config, opened.manual.tools);
          this.connections.set(manualId, base);
          return base;
        }
        const pending: UtcpConnection = { ...base, tools: [], pendingToolDigest: opened.digest };
        this.connections.set(manualId, pending);
        return pending;
      } finally {
        await closeOpened(opened, String(config.callTemplate.name ?? config.id));
      }
    } catch (error) {
      const connection: UtcpConnection = {
        manualId,
        manualName: config.name,
        status: "error",
        tools: [],
        error: errorText(error).slice(0, 4000),
      };
      if (this.pending.get(manualId) === attempt) this.connections.set(manualId, connection);
      return connection;
    } finally {
      if (this.pending.get(manualId) === attempt) this.pending.delete(manualId);
    }
  }

  async connectAll(context?: ToolContext): Promise<UtcpConnection[]> {
    const results: UtcpConnection[] = [];
    for (const config of this.configs.values()) {
      if (config.enabled !== false) results.push(await this.connect(config.id, context));
    }
    return results;
  }

  async callTool(manualId: string, utcpToolName: string, input: unknown, context: ToolContext): Promise<ToolResult> {
    const config = this.configs.get(manualId);
    if (!config || config.enabled === false) return { ok: false, message: "UTCP manual is missing or disabled" };
    try {
      this.assertOwner(config, context);
    } catch (error) {
      return { ok: false, message: errorText(error) };
    }
    if (!config.approvedToolDigest) return { ok: false, message: "UTCP tool definitions require review" };
    if (this.pending.has(manualId)) return { ok: false, message: "UTCP manual is reconnecting; retry after it finishes" };
    let opened: OpenedManual | undefined;
    try {
      opened = await this.openManual(config, context);
      if (this.configs.get(manualId) !== config || this.pending.has(manualId)) {
        return { ok: false, message: "UTCP manual changed while connecting; retry the call" };
      }
      if (opened.digest !== config.approvedToolDigest) {
        unregisterUtcpTools(this.registry, manualId);
        this.connections.set(manualId, {
          manualId,
          manualName: config.name,
          status: "connected",
          tools: [],
          manual: opened.manual,
          digest: opened.digest,
          pendingToolDigest: opened.digest,
        });
        return {
          ok: false,
          message: "UTCP tool definitions changed; review the manual again before use",
          data: { reviewRequired: true, manualId },
        };
      }
      const tool = opened.manual.tools.find((candidate) => candidate.name === utcpToolName);
      if (!tool) return { ok: false, message: `UTCP tool '${utcpToolName}' was not found` };
      if (input && typeof input === "object" && !Array.isArray(input) && Object.keys(input).some((key) => isSensitiveUtcpInputKey(key))) {
        return { ok: false, message: "Sensitive UTCP arguments must come from the approved vault-backed auth template, not tool input" };
      }
      // Replace the SDK's processed repository entry (which can contain
      // resolved auth_tools values) with the scrubbed, placeholder-only manual.
      await opened.client.config.tool_repository.saveManual(structuredClone(config.callTemplate), structuredClone(opened.manual));
      const value = await opened.client.callTool(utcpToolName, (input ?? {}) as Record<string, unknown>);
      const data = scrubUtcpValue(value, opened.loader);
      const text = typeof data === "string" ? data : JSON.stringify(data) ?? String(data);
      return {
        ok: true,
        message: text.length > MAX_RESULT_CHARS ? `${text.slice(0, MAX_RESULT_CHARS)}\n[truncated]` : text || "UTCP tool completed",
        data,
      };
    } catch (error) {
      return { ok: false, message: opened ? scrubUtcpText(errorText(error), opened.loader).slice(0, 4000) : errorText(error).slice(0, 4000) };
    } finally {
      if (opened) await closeOpened(opened, String(config.callTemplate.name ?? config.id));
    }
  }
}

function parametersFromUtcp(inputs: UtcpTool["inputs"]): ToolParametersSchema {
  const schema = inputs as unknown as Record<string, unknown>;
  return {
    ...schema,
    type: "object",
    properties: (schema.properties ?? {}) as ToolParametersSchema["properties"],
    required: Array.isArray(schema.required) ? schema.required.filter((item): item is string => typeof item === "string") : [],
  } as ToolParametersSchema;
}

export function utcpToolName(config: UtcpManualConfig, descriptor: UtcpTool): string {
  const prefix = `${String(config.callTemplate.name ?? config.id)}.`;
  const localName = descriptor.name.startsWith(prefix) ? descriptor.name.slice(prefix.length) : descriptor.name;
  return `utcp.${config.id}.${localName}`;
}

export function wrapUtcpTool(manager: UtcpManager, config: UtcpManualConfig, descriptor: UtcpTool): ToolDefinition {
  return {
    name: utcpToolName(config, descriptor),
    displayName: `${config.name}: ${descriptor.name}`,
    description: `[UTCP: ${config.name}] ${descriptor.description}`,
    parameters: parametersFromUtcp(descriptor.inputs),
    tier: "external",
    category: "external",
    source: "utcp",
    sourceMetadata: { kind: "utcp", manualId: config.id, manualName: config.name, ownerId: config.ownerId },
    risk: "high",
    defaultConsentLevel: "dangerous",
    discovery: {
      aliases: [descriptor.name, config.name],
      capabilities: [descriptor.description, ...(descriptor.tags ?? [])],
    },
    async execute(input, context) {
      return manager.callTool(config.id, descriptor.name, input, context);
    },
  };
}

export function registerUtcpTools(registry: ToolRegistry, manager: UtcpManager, config: UtcpManualConfig, tools: UtcpTool[]): number {
  const names = new Set<string>();
  for (const descriptor of tools) {
    const tool = wrapUtcpTool(manager, config, descriptor);
    if (names.has(tool.name) || registry.has(tool.name)) throw new Error(`UTCP tool name collision: ${tool.name}`);
    names.add(tool.name);
  }
  for (const descriptor of tools) registry.register(wrapUtcpTool(manager, config, descriptor));
  return tools.length;
}

export function unregisterUtcpTools(registry: ToolRegistry, manualId: string): number {
  const prefix = `utcp.${manualId}.`;
  const names = registry.listNames().filter((name) => name.startsWith(prefix));
  for (const name of names) registry.unregister(name);
  return names.length;
}
