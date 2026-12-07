import { fetchOpenCodeGoUsage } from "./subscription-usage-fetchers.js";
import { readOpenCodeGoCredential, setOpenCodeGoCredential } from "../providers/opencode-credentials.js";
import { getStateDirectory } from "../state-directory.js";
import { and, eq } from "drizzle-orm";
import { mkdirSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import type { JaitDB } from "../db/connection.js";
import { providerAccounts } from "../db/schema.js";
import { uuidv7 } from "../db/uuidv7.js";
import { AcpProvider, type AcpProviderConfig, type AcpMcpToolNameResolver } from "../providers/acp-provider.js";
import type { ProviderRegistry } from "../providers/registry.js";
import type { ClaudeRateLimitInfo, ProviderUsageService } from "./provider-usage.js";
import {
  claudeUsageRequestError, consumeCodexRateLimitResetCredit, fetchAntigravityUsage, fetchClaudeUsage,
  fetchCodexRateLimits, isCodexRateLimitsResponse, normalizeCodexRateLimits, parseClaudeUsage,
  type CodexResetCreditOutcome,
} from "./provider-quota-fetchers.js";
import { UsageRefreshCache } from "./usage-refresh-cache.js";

export interface ProviderAccountRecord {
  id: string;
  userId: string;
  providerType: string;
  nodeId: string;
  label: string;
  createdAt: string;
  updatedAt: string;
}

export interface ProviderAccountType {
  providerType: string;
  name: string;
  description: string;
  version?: string;
  distribution?: "binary" | "npx" | "uvx";
  icon?: string;
  website?: string;
  repository?: string;
}

export class ProviderAccountService {
  private readonly usageRefreshCache = new UsageRefreshCache<void>();
  private definitions: Map<string, AcpProviderConfig>;

  constructor(
    private readonly db: JaitDB,
    private readonly registry: ProviderRegistry,
    definitions: AcpProviderConfig[],
    private readonly accountsRoot = join(getStateDirectory(), "provider-accounts"),
    private readonly usageService?: ProviderUsageService,
    private readonly definitionsLoader?: () => Promise<AcpProviderConfig[]>,
    private readonly resolveMcpToolName?: AcpMcpToolNameResolver,
  ) {
    this.definitions = new Map(definitions.map((definition) => [definition.id, definition]));
  }

  load(): void {
    for (const account of this.db.select().from(providerAccounts).all()) {
      this.register(account);
    }
  }

  list(userId: string): ProviderAccountRecord[] {
    return this.db.select().from(providerAccounts).where(eq(providerAccounts.userId, userId)).all();
  }

  listTypes(): ProviderAccountType[] {
    return [...this.definitions.values()]
      .filter((definition) => definition.auth !== false)
      .map((definition) => ({
        providerType: definition.id,
        name: definition.name,
        description: definition.description,
        ...(definition.registry?.version ? { version: definition.registry.version } : {}),
        ...(definition.registry?.distribution ? { distribution: definition.registry.distribution } : {}),
        ...(definition.registry?.icon ? { icon: definition.registry.icon } : {}),
        ...(definition.registry?.website ? { website: definition.registry.website } : {}),
        ...(definition.registry?.repository ? { repository: definition.registry.repository } : {}),
      }));
  }

  async refreshTypes(): Promise<ProviderAccountType[]> {
    if (!this.definitionsLoader) return this.listTypes();
    const definitions = await this.definitionsLoader();
    if (definitions.length > 0) {
      this.definitions = new Map(definitions.map((definition) => [definition.id, definition]));
    }
    return this.listTypes();
  }

  getType(providerType: string): ProviderAccountType | null {
    return this.listTypes().find((type) => type.providerType === providerType) ?? null;
  }

  /** Spend a Codex reset credit for a gateway-owned profile, then record the fresh limits. */
  async consumeCodexResetCredit(
    id: string,
    userId: string,
    params: { idempotencyKey: string; creditId?: string | null },
  ): Promise<CodexResetCreditOutcome> {
    const account = this.get(id, userId);
    if (!account || account.providerType !== "codex") throw new Error("Codex profile not found");
    if (account.nodeId !== "gateway") throw new Error("Resets can only be spent for profiles on this gateway.");
    const outcome = await consumeCodexRateLimitResetCredit(this.accountHome(account.id), params);
    try {
      this.usageService?.recordCodexRateLimits(account.id, await fetchCodexRateLimits(this.accountHome(account.id)));
    } catch { /* the next usage refresh will pick it up */ }
    return outcome;
  }

  /** Refresh quota on the device that owns each account. */
  async refreshUsage(userId: string, options: {
    force?: boolean;
    readRemoteUsage?: (account: ProviderAccountRecord) => Promise<unknown>;
  } = {}): Promise<Record<string, string>> {
    const usage = this.usageService;
    if (!usage) return {};
    const errors: Record<string, string> = {};
    await Promise.all(this.list(userId).map(async (account) => {
      const { id, providerType, nodeId } = account;
      const remote = nodeId !== "gateway";
      if (providerType !== "codex" && providerType !== "claude-code"
        && (remote || (providerType !== "opencode" && providerType !== "antigravity-acp"))) return;
      try {
        await this.usageRefreshCache.run(id, async () => {
          let response: unknown;
          if (remote) {
            if (!options.readRemoteUsage) throw new Error("This device is unavailable for usage refresh.");
            response = await options.readRemoteUsage(account);
          }
          if (providerType === "codex") {
            const limits = remote ? response : await fetchCodexRateLimits(this.accountHome(id));
            if (!isCodexRateLimitsResponse(limits)) throw new Error("Codex returned an unexpected usage response.");
            usage.recordCodexRateLimits(id, normalizeCodexRateLimits(limits));
          } else if (providerType === "claude-code") {
            if (remote && (!response || typeof response !== "object" || !("status" in response)
              || typeof response.status !== "number")) throw new Error("Claude returned an unexpected usage response.");
            const result = response as { status: number; retryAfter?: unknown; usage?: unknown } | undefined;
            if (result && result.status !== 200) {
              throw claudeUsageRequestError(result.status, typeof result.retryAfter === "string" ? result.retryAfter : null);
            }
            const windows = result ? parseClaudeUsage(result.usage) : await fetchClaudeUsage(join(this.accountHome(id), ".claude"));
            for (const window of windows) {
              usage.recordClaudeRateLimit(id, providerType, {
                status: window.utilization >= 1 ? "rejected" : "allowed",
                rateLimitType: window.type,
                utilization: window.utilization,
                ...(window.resetsAt != null ? { resetsAt: window.resetsAt } : {}),
              });
            }
          } else if (providerType === "opencode") {
            const key = readOpenCodeGoCredential({ HOME: this.accountHome(id) });
            if (key) usage.recordOpenCodeGoUsage(id, await fetchOpenCodeGoUsage(key));
          } else {
            usage.recordAntigravityUsage(id, await fetchAntigravityUsage(this.accountHome(id)));
          }
        }, { force: options.force });
      } catch (error) {
        errors[id] = error instanceof Error ? error.message : `${providerType} usage refresh failed`;
      }
    }));
    return errors;
  }

  get(id: string, userId: string): ProviderAccountRecord | null {
    return this.db.select().from(providerAccounts).where(and(
      eq(providerAccounts.id, id),
      eq(providerAccounts.userId, userId),
    )).get() ?? null;
  }

  create(userId: string, providerType: string, label: string, nodeId = "gateway"): ProviderAccountRecord {
    const definition = this.definitions.get(providerType);
    if (!definition || definition.auth === false) {
      throw new Error(`Provider accounts are not supported for ${providerType}`);
    }
    const normalizedLabel = this.normalizeLabel(label);
    const now = new Date().toISOString();
    const account: ProviderAccountRecord = {
      id: `${providerType}-${uuidv7()}`,
      userId,
      providerType,
      nodeId: nodeId.trim() || "gateway",
      label: normalizedLabel,
      createdAt: now,
      updatedAt: now,
    };
    this.db.insert(providerAccounts).values(account).run();
    this.register(account);
    return account;
  }

  connectOpenCodeGo(id: string, userId: string, apiKey: string): boolean {
    const account = this.get(id, userId);
    if (!account) return false;
    if (account.providerType !== "opencode") throw new Error("Choose an OpenCode account.");
    if (account.nodeId !== "gateway") throw new Error("Connect Go on the account's owning device.");
    setOpenCodeGoCredential(apiKey, {HOME: this.accountHome(id)});
    // New probes must read the new credentials and discard cached model/auth state.
    const provider = this.registry.get(id);
    if (provider instanceof AcpProvider) provider.resetModels();
    else this.register(account);
    return true;
  }

  async rename(id: string, userId: string, label: string): Promise<ProviderAccountRecord | null> {
    const account = this.get(id, userId);
    if (!account) return null;
    const normalizedLabel = this.normalizeLabel(label);
    const updatedAt = new Date().toISOString();
    this.db.update(providerAccounts).set({ label: normalizedLabel, updatedAt })
      .where(and(eq(providerAccounts.id, id), eq(providerAccounts.userId, userId))).run();
    const updated = { ...account, label: normalizedLabel, updatedAt };
    const provider = this.registry.getForUser(id, userId);
    const definition = this.definitions.get(account.providerType);
    if (provider && definition) provider.info.name = `${definition.name}: ${normalizedLabel}`;
    return updated;
  }

  async delete(id: string, userId: string): Promise<boolean> {
    const account = this.get(id, userId);
    if (!account) return false;
    await this.registry.unregister(id);
    this.db.delete(providerAccounts).where(and(
      eq(providerAccounts.id, id),
      eq(providerAccounts.userId, userId),
    )).run();
    if (account.nodeId === "gateway") rmSync(this.accountHome(id), { recursive: true, force: true });
    return true;
  }

  /** Subscribes to a provider's events to capture Claude Code's real subscription rate-limit data (see provider-usage.ts). */
  private trackUsage(provider: AcpProvider, account: ProviderAccountRecord): void {
    if (!this.usageService || account.providerType !== "claude-code") return;
    const usageService = this.usageService;
    provider.onEvent((event) => {
      if (event.type !== "activity" || event.kind !== "usage_update") return;
      const payload = event.payload as { _meta?: Record<string, unknown> } | undefined;
      const rateLimit = payload?._meta?.["_claude/rateLimit"] as ClaudeRateLimitInfo | undefined;
      if (rateLimit) usageService.recordClaudeRateLimit(account.id, account.providerType, rateLimit);
    });
  }

  private register(account: ProviderAccountRecord): void {
    const definition = this.definitions.get(account.providerType);
    if (!definition) return;
    const accountHome = this.accountHome(account.id);
    if (account.nodeId !== "gateway") {
      const provider = new AcpProvider({
        ...definition,
        id: account.id,
        providerType: account.providerType,
        ownerUserId: account.userId,
        executionNodeId: account.nodeId,
        name: `${definition.name}: ${account.label}`,
        auth: false,
      }, this.resolveMcpToolName);
      this.trackUsage(provider, account);
      this.registry.register(provider);
      return;
    }
    mkdirSync(accountHome, { recursive: true, mode: 0o700 });
    const env = {
      ...definition.env,
      HOME: accountHome,
      USERPROFILE: accountHome,
      XDG_CONFIG_HOME: join(accountHome, ".config"),
      XDG_DATA_HOME: join(accountHome, ".local", "share"),
      XDG_CACHE_HOME: join(accountHome, ".cache"),
      NPM_CONFIG_CACHE: definition.env?.NPM_CONFIG_CACHE
        ?? process.env.NPM_CONFIG_CACHE
        ?? process.env.npm_config_cache
        ?? join(homedir(), ".npm"),
      ...(account.providerType === "codex"
        ? { CODEX_HOME: accountHome, OPENAI_API_KEY: "" }
        : {}),
      ...(account.providerType === "claude-code"
        ? { CLAUDE_CONFIG_DIR: join(accountHome, ".claude"), ANTHROPIC_API_KEY: "" }
        : {}),
    };
    const provider = new AcpProvider({
      ...definition,
      id: account.id,
      providerType: account.providerType,
      ownerUserId: account.userId,
      name: `${definition.name}: ${account.label}`,
      env,
    }, this.resolveMcpToolName);
    this.trackUsage(provider, account);
    this.registry.register(provider);
  }

  private accountHome(id: string): string {
    return join(this.accountsRoot, id);
  }

  private normalizeLabel(label: string): string {
    const normalizedLabel = label.trim();
    if (!normalizedLabel) throw new Error("Account label is required");
    if (normalizedLabel.length > 80) throw new Error("Account label must be 80 characters or fewer");
    return normalizedLabel;
  }
}
