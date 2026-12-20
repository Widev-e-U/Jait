import { lookup as dnsLookup } from "node:dns/promises";
import { Serializer, VariableLoaderSerializer, type VariableLoader } from "@utcp/sdk";
import type { ToolContext } from "./contracts.js";
import type { SecretInputService } from "../services/secret-input.js";
import type { UserSecretService } from "../services/user-secrets.js";
import { isSensitiveUtcpInputKey } from "./input-redaction.js";

export const UTCP_VAULT_SECRET_TYPE = "api-key";
export const UTCP_API_KEY_VARIABLE = "JAIT_API_KEY";

export interface UtcpResolvedAddress {
  address: string;
  family: number;
}

export type UtcpAddressResolver = (hostname: string) => Promise<UtcpResolvedAddress[]>;

export interface UtcpVaultLoaderOptions {
  userId: string;
  manualName: string;
  variables: Record<string, string>;
  vault: UserSecretService;
  secretInput?: SecretInputService;
  context?: ToolContext;
  allowPrompt?: boolean;
  allowPrivateNetwork?: boolean;
  allowLoopback?: boolean;
  resolveAddresses?: UtcpAddressResolver;
}

export interface ResolvedUtcpVariable {
  variable: string;
  value: string;
}

function placeholder(variable: string): string {
  return "$" + "{" + variable + "}";
}

export function utcpVariableNamespace(manualName: string): string {
  return manualName.replace(/_/g, "__");
}

export function utcpEffectiveVariable(manualName: string, variable: string): string {
  return `${utcpVariableNamespace(manualName)}_${variable}`;
}

function validVaultKey(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= 128 && value === value.trim() && !/\p{C}/u.test(value);
}

/**
 * UTCP variable loader backed only by the owning user's Memory → Secrets
 * entries. Unknown variables throw instead of falling through to process.env.
 */
export class JaitVaultVariableLoader implements VariableLoader {
  readonly variable_loader_type = "jait_vault";
  private readonly resolved = new Map<string, ResolvedUtcpVariable>();
  private readonly pending = new Map<string, Promise<string>>();

  constructor(private readonly options: UtcpVaultLoaderOptions) {
    if (!options.userId || !/^[a-zA-Z0-9_]+$/.test(options.manualName)) {
      throw new Error("A user and valid UTCP manual name are required for vault resolution");
    }
    for (const [variable, vaultKey] of Object.entries(options.variables)) {
      if (!/^[a-zA-Z0-9_]+$/.test(variable) || !validVaultKey(vaultKey)) {
        throw new Error("Invalid UTCP vault variable mapping");
      }
    }
  }

  networkPolicy(): { allowPrivateNetwork: boolean; allowLoopback: boolean } {
    return {
      allowPrivateNetwork: this.options.allowPrivateNetwork === true,
      allowLoopback: this.options.allowLoopback === true,
    };
  }

  abortSignal(): AbortSignal | undefined {
    return this.options.context?.signal;
  }

  resolveAddresses(hostname: string): Promise<UtcpResolvedAddress[]> {
    return this.options.resolveAddresses?.(hostname) ?? dnsLookup(hostname, { all: true, verbatim: true });
  }

  private mapping(effectiveKey: string): { variable: string; vaultKey: string } | undefined {
    const prefix = `${utcpVariableNamespace(this.options.manualName)}_`;
    const variable = effectiveKey.startsWith(prefix) ? effectiveKey.slice(prefix.length) : effectiveKey;
    const vaultKey = this.options.variables[effectiveKey] ?? this.options.variables[variable];
    return vaultKey ? { variable, vaultKey } : undefined;
  }

  hasMapping(variable: string): boolean {
    return Boolean(this.options.variables[variable] ?? this.options.variables[utcpEffectiveVariable(this.options.manualName, variable)]);
  }

  private async readVault(vaultKey: string, variable: string): Promise<string> {
    const { vault, userId, context, secretInput, allowPrompt } = this.options;
    const existing = vault.getValue(userId, UTCP_VAULT_SECRET_TYPE, vaultKey);
    if (existing) return existing;
    const interactive = allowPrompt === true && context?.userId === userId && context.sessionId &&
      !["scheduler", "workflow"].includes(context.requestedBy) &&
      (context.requestedBy !== "mcp-client" || context.settingsAccess);
    if (!interactive || !secretInput) {
      throw new Error(`No Memory → Secrets API key named '${vaultKey}' is available for UTCP variable '${variable}'`);
    }
    const saved = vault.list(userId, UTCP_VAULT_SECRET_TYPE).find((item) => item.key === vaultKey);
    const value = await secretInput.requestSecret({
      sessionId: context.consentSessionId ?? context.sessionId,
      userId,
      title: "Connect a UTCP manual",
      requestedBy: "utcp.add_manual",
      prompt: `Enter the API key for Memory → Secrets entry '${vaultKey}'. It will be stored in Jait's vault and used only for UTCP manual '${this.options.manualName}'.`,
      rememberable: false,
      rememberLabel: vaultKey,
      secretType: UTCP_VAULT_SECRET_TYPE,
      secretKey: vaultKey,
      savedSecretId: saved?.id,
      signal: context.signal,
    });
    if (!value) throw new Error(`No API key was provided for UTCP variable '${variable}'`);
    const hasControlCharacters = Array.from(value).some((character) => {
      const code = character.charCodeAt(0);
      return code <= 0x1f || code === 0x7f;
    });
    if (value.length > 8192 || hasControlCharacters) {
      throw new Error("The API key must be a single line of up to 8192 characters");
    }
    // The UI offers no optional Remember checkbox because this flow always
    // provisions the key into Memory → Secrets after the explicit prompt.
    vault.save({ userId, type: UTCP_VAULT_SECRET_TYPE, key: vaultKey, label: vaultKey, value });
    return value;
  }

  async get(effectiveKey: string): Promise<string> {
    const mapping = this.mapping(effectiveKey);
    if (!mapping) throw new Error(`UTCP variable '${effectiveKey}' is not mapped to a Jait vault key`);
    const previous = this.resolved.get(effectiveKey);
    if (previous) return previous.value;
    const inFlight = this.pending.get(effectiveKey);
    if (inFlight) return inFlight;
    const request = this.readVault(mapping.vaultKey, mapping.variable).then((value) => {
      this.resolved.set(effectiveKey, { variable: mapping.variable, value });
      return value;
    }).finally(() => this.pending.delete(effectiveKey));
    this.pending.set(effectiveKey, request);
    return request;
  }

  entries(): Array<{ effectiveKey: string; variable: string; value: string }> {
    return [...this.resolved.entries()].map(([effectiveKey, entry]) => ({ effectiveKey, ...entry }));
  }

  clear(): void {
    this.resolved.clear();
    this.pending.clear();
  }
}

class JaitVaultVariableLoaderSerializer extends Serializer<VariableLoader> {
  toDict(_obj: VariableLoader): Record<string, unknown> {
    return { variable_loader_type: "jait_vault" };
  }

  validateDict(obj: Record<string, unknown>): VariableLoader {
    if (obj instanceof JaitVaultVariableLoader) return obj;
    throw new Error("Invalid Jait vault variable loader");
  }
}

let vaultSerializerRegistered = false;
export function registerJaitVaultVariableLoader(): void {
  if (vaultSerializerRegistered) return;
  VariableLoaderSerializer.registerVariableLoader("jait_vault", new JaitVaultVariableLoaderSerializer(), true);
  vaultSerializerRegistered = true;
}

export function scrubUtcpText(text: string, loader: JaitVaultVariableLoader, replacement = "[redacted]"): string {
  let output = text;
  const entries = loader.entries().sort((a, b) => b.value.length - a.value.length);
  for (const entry of entries) {
    if (!entry.value) continue;
    const next = replacement === "placeholder" ? placeholder(entry.variable) : replacement;
    output = output.split(entry.value).join(next);
  }
  return output;
}

export function scrubUtcpValue<T>(value: T, loader: JaitVaultVariableLoader, replacement = "[redacted]", depth = 0): T {
  if (depth > 32) throw new Error("UTCP value is nested too deeply");
  if (typeof value === "string") return scrubUtcpText(value, loader, replacement) as T;
  if (Array.isArray(value)) return value.map((item) => scrubUtcpValue(item, loader, replacement, depth + 1)) as T;
  if (value && typeof value === "object") {
    const output: Record<string, unknown> = {};
    for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
      output[key] = scrubUtcpValue(item, loader, replacement, depth + 1);
    }
    return output as T;
  }
  return value;
}

export function assertNoUtcpSecrets(value: unknown, loader: JaitVaultVariableLoader): void {
  const serialized = JSON.stringify(value);
  for (const entry of loader.entries()) {
    if (entry.value && serialized.includes(entry.value)) {
      throw new Error("UTCP discovery returned a credential in a tool definition");
    }
  }
}

const VARIABLE_PATTERN = /\$\{([a-zA-Z0-9_]+)\}|\$([a-zA-Z0-9_]+)/g;

export function utcpVariables(value: unknown): string[] {
  const found = new Set<string>();
  const visit = (current: unknown, depth: number): void => {
    if (depth > 32) throw new Error("UTCP template is nested too deeply");
    if (typeof current === "string") {
      if (current.includes("$ref")) return;
      const pattern = new RegExp(VARIABLE_PATTERN.source, "g");
      for (const match of current.matchAll(pattern)) found.add(match[1] ?? match[2]!);
      return;
    }
    if (Array.isArray(current)) {
      for (const item of current) visit(item, depth + 1);
      return;
    }
    if (current && typeof current === "object") {
      for (const item of Object.values(current)) visit(item, depth + 1);
    }
  };
  visit(value, 0);
  return [...found];
}

export function missingUtcpVaultMappings(value: unknown, loader: JaitVaultVariableLoader): string[] {
  return utcpVariables(value).filter((variable) => !loader.hasMapping(variable));
}

const SENSITIVE_FIELDS = new Set([
  "api_key", "apikey", "password", "client_secret", "clientsecret", "access_token", "accesstoken",
  "refresh_token", "refreshtoken", "id_token", "idtoken", "secret", "token", "authorization",
  "proxy_authorization", "proxyauthorization",
]);

function normalizedField(key: string): string {
  return key.replace(/([a-z])([A-Z])/g, "$1_$2").toLowerCase().replace(/-/g, "_");
}

function containsVariable(value: string): boolean {
  return new RegExp(VARIABLE_PATTERN.source, "g").test(value);
}

const SUPPORTED_AUTH_TYPES = new Set(["api_key", "basic", "oauth2_user"]);

/** Reject auth flows whose network requests bypass Jait's guarded HTTP path. */
export function assertSupportedUtcpAuth(value: unknown): void {
  const visit = (current: unknown, depth: number): void => {
    if (depth > 32) throw new Error("UTCP template is nested too deeply");
    if (Array.isArray(current)) {
      for (const item of current) visit(item, depth + 1);
      return;
    }
    if (!current || typeof current !== "object") return;
    for (const [key, item] of Object.entries(current)) {
      if (normalizedField(key) === "auth_type" && typeof item === "string" && !SUPPORTED_AUTH_TYPES.has(item)) {
        throw new Error(`UTCP auth type '${item}' is not supported; use api_key, basic, or a vault-provisioned oauth2_user token`);
      }
      visit(item, depth + 1);
    }
  };
  visit(value, 0);
}

/** Reject literal credentials in call templates before they reach persistence. */
export function assertNoPlaintextUtcpCredentials(value: unknown): void {
  const visit = (current: unknown, parentKey = "", depth = 0): void => {
    if (depth > 32) throw new Error("UTCP template is nested too deeply");
    if (Array.isArray(current)) {
      for (const item of current) visit(item, parentKey, depth + 1);
      return;
    }
    if (!current || typeof current !== "object") return;
    for (const [key, item] of Object.entries(current)) {
      const field = normalizedField(key);
      const sensitive = SENSITIVE_FIELDS.has(field) || isSensitiveUtcpInputKey(key, parentKey === "headers");
      if (sensitive && typeof item === "string" && item && !containsVariable(item)) {
        throw new Error(`Plaintext credential in '${key}' is not allowed; use a \${VARIABLE} placeholder and a Jait vault mapping`);
      }
      visit(item, field, depth + 1);
    }
  };
  visit(value);
}
