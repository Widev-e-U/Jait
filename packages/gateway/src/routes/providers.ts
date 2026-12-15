import { createHash } from "node:crypto";
import { UsageRateLimitError, UsageRefreshCache } from "../services/usage-refresh-cache.js";
import type { UsageSummaryPayload } from "../services/usage-summary.js";
import { fetchOllamaSettingsUsage, fetchOpenCodeGoUsage, normalizeOllamaSession } from "../services/subscription-usage-fetchers.js";
import { callJaitLlmCompletion } from "../services/jait-llm.js";
/**
 * Provider REST routes.
 *
 * Lists available providers, exposes auth flows, and returns
 * dynamically-fetched model catalogues for each backend.
 *
 *   GET    /api/providers                  — list available providers
 *   GET    /api/providers/:id/auth/status  — get provider auth status
 *   POST   /api/providers/:id/auth/login   — start provider login
 *   POST   /api/providers/:id/auth/logout  — log out provider
 *   POST   /api/providers/:id/update       — update a supported provider CLI
 *   GET    /api/providers/:id/models       — list models for a provider
 *   POST   /api/providers/omniroute/test   — probe a self-hosted OmniRoute router
 *   POST   /api/providers/models/reset     — drop cached model catalogues so the next fetch is fresh
 */

import type { FastifyInstance } from "fastify";
import type { AppConfig } from "../config.js";
import type { ProviderRegistry } from "../providers/registry.js";
import type { ProviderLoginTerminal } from "../providers/provider-login-terminal.js";
import type { CliProviderAdapter, ProviderAuthStatus, ProviderId, ProviderUpdateInfo } from "../providers/contracts.js";
import { listJaitModels } from "../services/jait-models.js";
import type { SessionService } from "../services/sessions.js";
import type { UserService } from "../services/users.js";
import { REFRESHABLE_USAGE_PROVIDERS, type ProviderAccountService } from "../services/provider-accounts.js";
import type { ProviderUsageService, ProviderUsageSnapshot } from "../services/provider-usage.js";
import {
  fetchOllamaUsage,
  probeOllamaAccount,
  describeOllamaUsageGap,
  OllamaUsageError,
  type OllamaCloudAccount,
} from "../services/provider-quota-fetchers.js";
import { getOllamaUsageSetup } from "../services/ollama-usage-setup.js";
import { fetchSignedInOllamaUsage } from "../services/ollama-device-auth.js";
import { summarizeProviderUsage } from "../services/usage-summary.js";
import type { SqliteDatabase } from "../db/sqlite-shim.js";
import type { WsControlPlane } from "../ws.js";
import { requireAuth } from "../security/http-auth.js";
import { ProviderSnapshotCache, type ProviderSnapshot } from "../providers/provider-snapshot.js";
import { resetModelFetcherCaches } from "../providers/model-fetchers.js";
import { RemoteCliProvider } from "../providers/remote-cli-provider.js";
import { ProviderUpdateService } from "../services/provider-updates.js";
import { isJaitBackend, JAIT_BACKEND_DEFAULT_URLS, normalizeJaitBackendBaseUrl, parseJaitBackendInstances } from "@jait/shared";

// ── Route registration ───────────────────────────────────────────

const GATEWAY_NODE_NAME = "Gateway";

/** Probe budget for the OmniRoute connection test — long enough for a cold local start. */
const OMNIROUTE_PROBE_TIMEOUT_MS = 8_000;
const REMOTE_UPDATE_CACHE_TTL_MS = 6 * 60 * 60 * 1_000;
const REMOTE_UPDATE_RETRY_MS = 60_000;
// A slow node must leave time for the response to reach the picker before its deadline.
const REMOTE_LIST_AUTH_TIMEOUT_MS = 8_000;

function isOllamaCloudUrl(raw: string): boolean {
  try {
    const hostname = new URL(normalizeJaitBackendBaseUrl(raw, "ollama")).hostname.toLowerCase();
    return hostname === "ollama.com" || hostname.endsWith(".ollama.com");
  } catch {
    return false;
  }
}

type ProviderInfoPayload = ProviderSnapshot & { nodeId: string; nodeName: string; update?: ProviderUpdateInfo; icon?: string };

interface RemoteProviderPayload {
  nodeId: string;
  nodeName: string;
  platform: string;
  providers: string[];
  availableProviderTypes?: string[];
  providerStatuses?: Array<{
    id: string;
    providerType?: string;
    name?: string;
    installed: boolean;
    authenticated: boolean | null;
    detail?: string;
    icon?: string;
    update?: ProviderInfoPayload["update"];
  }>;
}

export interface ProviderRouteDeps {
  providerRegistry: ProviderRegistry;
  providerAccountService?: ProviderAccountService;
  providerUsageService?: ProviderUsageService;
  sessionService?: SessionService;
  userService?: UserService;
  ws?: WsControlPlane;
  sqlite?: SqliteDatabase;
  providerUpdateService?: ProviderUpdateService;
}

export function registerProviderRoutes(
  app: FastifyInstance,
  config: AppConfig,
  deps: ProviderRouteDeps,
): void {
  const { providerRegistry, ws } = deps;
  const providerUpdates = deps.providerUpdateService ?? new ProviderUpdateService();
  // Background version checks spawn provider CLIs and hit the npm registry, so
  // they stay off in tests. Vitest sets `VITEST=true`, and some environments
  // expose an ambient `NODE_ENV=production`, so check both rather than relying
  // on `NODE_ENV` alone. Injecting a service (e.g. in tests) still forces it on.
  const inTestEnvironment = process.env.NODE_ENV === "test" || process.env.VITEST === "true";
  const providerUpdateChecksEnabled = Boolean(deps.providerUpdateService) || !inTestEnvironment;
  if (providerUpdateChecksEnabled) providerUpdates.start();
  app.addHook("onClose", async () => providerUpdates.stop());
  const remoteUpdateCache = new Map<string, { value: ProviderUpdateInfo | null; nextCheckAt: number }>();

  const getCachedRemoteUpdateStatus = (
    nodeId: string,
    providerId: string,
    providerType: string,
  ): ProviderUpdateInfo | null => {
    if (!ws || !providerUpdateChecksEnabled || !providerUpdates.supports(providerType)) return null;
    const key = `${nodeId}:${providerType}`;
    const cached = remoteUpdateCache.get(key);
    if (cached && Date.now() < cached.nextCheckAt) return cached.value;

    const pending = { value: cached?.value ?? null, nextCheckAt: Infinity };
    remoteUpdateCache.set(key, pending);
    void ws.proxyProviderOp<ProviderUpdateInfo | null>(nodeId, "update-status", {
      providerId,
      providerType,
    }).catch(() => null).then((value) => {
      // An explicit update may have recorded a newer version while this check ran.
      if (remoteUpdateCache.get(key) !== pending) return;
      remoteUpdateCache.set(key, {
        value: value ?? pending.value,
        nextCheckAt: Date.now() + (value ? REMOTE_UPDATE_CACHE_TTL_MS : REMOTE_UPDATE_RETRY_MS),
      });
    });
    return pending.value;
  };

  // Availability + auth probing is expensive (spawns provider CLIs / ACP agents).
  // Compute it once, serve from cache, and refresh in the background so page
  // loads are instant. Warm it now so the first request never pays the cost.
  const snapshotCache = new ProviderSnapshotCache(providerRegistry);
  snapshotCache.warm();

  const resolveProvider = (id: string, userId: string): CliProviderAdapter | undefined => {
    const account = deps.providerAccountService?.get(id, userId);
    if (account && account.nodeId !== "gateway") {
      if (!ws) return undefined;
      const node = ws.getFsNodes().find((candidate) => candidate.id === account.nodeId && !candidate.isGateway);
      if (!node) return undefined;
      return new RemoteCliProvider(ws, node.id, account.id, account.providerType);
    }
    return providerRegistry.getForUser(id as ProviderId, userId);
  };

  app.get("/api/provider-accounts", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const providerTypes = await deps.providerAccountService?.refreshTypes() ?? [];
    return {
      accounts: deps.providerAccountService?.list(authUser.id) ?? [],
      providerTypes,
    };
  });

  app.get("/api/provider-usage", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const accountIds = (deps.providerAccountService?.list(authUser.id) ?? []).map((account) => account.id);
    return { usage: deps.providerUsageService?.listForUser(accountIds) ?? [] };
  });

  // Subscription usage by connected provider profile. Ollama is a Jait
  // backend profile because requests to it are routed through the Jait provider.
  const usageRefreshCache = new UsageRefreshCache<UsageSummaryPayload>();
  const backendUsageCache = new UsageRefreshCache<{ account?: OllamaCloudAccount; error?: Error }>();
  async function readUsageSummary(userId: string, refresh: boolean, force = false, profileId?: string): Promise<UsageSummaryPayload> {
    const matchesProfile = (id: string) => profileId === undefined || id === profileId;
    const accounts = (deps.providerAccountService?.list(userId) ?? []).filter(account => matchesProfile(account.id));
    const quotaErrors: Record<string, string> = {};
    const settings = deps.userService?.getSettings(userId);
    const apiKeys = settings?.apiKeys ?? {};
    const instances = parseJaitBackendInstances(apiKeys["JAIT_BACKEND_INSTANCES"]);
    const configuredOllamaBackends = instances.filter((instance) => instance.type === "ollama");
    const hasLegacyOllama =
      settings?.jaitBackend === "ollama" || Boolean(apiKeys["OLLAMA_URL"]?.trim()) || Boolean(apiKeys["OLLAMA_SESSION_COOKIE"]);
    const ollamaBackends = configuredOllamaBackends.length > 0
      ? configuredOllamaBackends
      : hasLegacyOllama
        ? [{
            id: "ollama",
            type: "ollama" as const,
            name: "Ollama",
            baseUrl: apiKeys["OLLAMA_URL"]?.trim() || JAIT_BACKEND_DEFAULT_URLS.ollama,
          }]
        : [];
    const explicitCloudApiKey = apiKeys["OLLAMA_API_KEY"]?.trim();

    // Signed-in Ollama Cloud account per backend, used for the modal's account
    // line and plan badge even when no quota buckets are available.
    const ollamaAccounts = new Map<string, OllamaCloudAccount>();

    const refreshBackend = async (id: string, configuration: unknown[], load: () => Promise<{ account?: OllamaCloudAccount; error?: Error }>) => {
      const digest = createHash("sha256").update(JSON.stringify(configuration)).digest("hex");
      try {
        const result = await backendUsageCache.run(`${id}:${digest}`, load, {
          force,
          failed: (value) => Boolean(value.error),
          retryAt: (value) => value.error instanceof UsageRateLimitError ? value.error.retryAt : undefined,
        });
        if (result.account) ollamaAccounts.set(id, result.account);
        if (result.error) quotaErrors[id] = result.error.message;
      } catch (error) {
        quotaErrors[id] = error instanceof Error ? error.message : "Usage refresh failed";
      }
    };

    const goBackends = instances.filter(instance => instance.type === "opencode-go");
    if (goBackends.length === 0 && (settings?.jaitBackend === "opencode-go" || apiKeys["OPENCODE_GO_API_KEY"])) {
      goBackends.push({ id: "opencode-go", type: "opencode-go", name: "OpenCode Go", baseUrl: JAIT_BACKEND_DEFAULT_URLS["opencode-go"], apiKey: apiKeys["OPENCODE_GO_API_KEY"] });
    }

    const scopedOllamaBackends = ollamaBackends.filter(backend => matchesProfile(`jait-backend:${userId}:${backend.id}`));
    const scopedGoBackends = goBackends.filter(backend => matchesProfile(`jait-backend:${userId}:${backend.id}`));

    if (refresh) await Promise.all([
      accounts.length > 0 && deps.providerAccountService?.refreshUsage(userId, profileId === undefined ? { force } : { force, profileId })
        .then((errors) => { Object.assign(quotaErrors, errors); }),
      ...scopedOllamaBackends.map(async (backend) => {
        const id = `jait-backend:${userId}:${backend.id}`;
        const cloud = isOllamaCloudUrl(backend.baseUrl);
        const backendApiKey = "apiKey" in backend ? backend.apiKey?.trim() : undefined;
        // A Cloud backend can use its own key. A daemon can use its device login.
        const usageApiKey = cloud ? explicitCloudApiKey || backendApiKey : explicitCloudApiKey;
        const sessionCookie = apiKeys["OLLAMA_SESSION_COOKIE"];
        await refreshBackend(id, ["ollama", backend.baseUrl, usageApiKey, sessionCookie], async () => {
          const probe = await probeOllamaAccount({ baseUrl: backend.baseUrl, apiKey: usageApiKey });
          if (probe.rateLimitError) throw probe.rateLimitError;
          const account = probe.account ?? undefined;
          if (!deps.providerUsageService) return { account };
          const failureHint = describeOllamaUsageGap({ baseUrl: backend.baseUrl, cloud, probe });
          if (!sessionCookie && !usageApiKey && !account) return { error: new Error(failureHint) };
          try {
            const usage = usageApiKey
              ? await fetchOllamaUsage(usageApiKey)
              : account
                ? await fetchSignedInOllamaUsage(backend.baseUrl, account)
                : await fetchOllamaSettingsUsage(sessionCookie!);
            deps.providerUsageService.recordOllamaUsage(id, usage, account?.plan ?? null, account?.email ?? account?.name ?? null);
            return { account };
          } catch (error) {
            if (error instanceof OllamaUsageError && error.status === 401 && usageApiKey) {
              return { account, error: new Error("Ollama rejected this API key. Re-enter a valid Ollama Cloud key for this backend.") };
            }
            if (error instanceof OllamaUsageError && error.status === 404) return { account, error: new Error(failureHint) };
            return { account, error: error instanceof Error ? error : new Error("Ollama usage refresh failed") };
          }
        });
      }),
      ...scopedGoBackends.map(async (backend) => {
        const id = `jait-backend:${userId}:${backend.id}`;
        const key = backend.apiKey?.trim() || apiKeys["OPENCODE_GO_API_KEY"]?.trim();
        if (!key) { quotaErrors[id] = "Connect OpenCode Go in Settings to load subscription usage."; return; }
        await refreshBackend(id, ["opencode-go", key], async () => {
          deps.providerUsageService?.recordOpenCodeGoUsage(id, await fetchOpenCodeGoUsage(key));
          return {};
        });
      }),
    ]);
    const ollamaQuotaAccountIds = scopedOllamaBackends.map(
      (backend) => `jait-backend:${userId}:${backend.id}`,
    );
    const quotaAccountIds = [
      ...accounts.map((account) => account.id),
      ...ollamaQuotaAccountIds,
      ...scopedGoBackends.map(backend => `jait-backend:${userId}:${backend.id}`),
    ];
    const quotas = deps.providerUsageService?.listForUser(quotaAccountIds) ?? [];
    const nodeNames = new Map(ws?.getNodeRegistry?.().nodes.map((node) => [node.id, node.name]));
    // Labels and logos come from the loaded provider definitions, so every
    // selectable provider type — including registry agents added later —
    // is named and iconed in the usage modal without per-provider code.
    const accountTypes = deps.providerAccountService?.listTypes?.() ?? [];
    const providerTypeLabels = new Map(accountTypes.map((type) => [type.providerType, type.name]));
    const providerTypeIcons = new Map(accountTypes.flatMap((type) => type.icon ? [[type.providerType, type.icon] as const] : []));
    const summary = summarizeProviderUsage(accounts, quotas, {
      quotaErrors,
      nodeNames,
      providerTypeLabels,
      providerTypeIcons,
      usageSupportedTypes: REFRESHABLE_USAGE_PROVIDERS,
      jaitBackendProfiles: [...scopedGoBackends.map(backend => ({ id: `jait-backend:${userId}:${backend.id}`, quotaAccountId: `jait-backend:${userId}:${backend.id}`, providerType: "opencode-go", providerLabel: "OpenCode Go", profileLabel: backend.name, planType: "Go" })), ...scopedOllamaBackends.map((backend) => {
        const quotaAccountIdValue = `jait-backend:${userId}:${backend.id}`;
        const account = ollamaAccounts.get(quotaAccountIdValue);
        const cached = quotas.find(
          (quota) => quota.accountId === quotaAccountIdValue && (quota.planType || quota.accountLabel),
        );
        return {
          id: quotaAccountIdValue,
          providerType: "ollama",
          providerLabel: "Ollama",
          profileLabel: backend.name,
          quotaAccountId: quotaAccountIdValue,
          accountLabel: account?.email ?? account?.name ?? cached?.accountLabel ?? null,
          planType: account?.plan ?? cached?.planType ?? null,
        };
      })],
    });
    await Promise.all(summary.profiles.map(async (profile) => {
      const backend = scopedOllamaBackends.find((item) => profile.id === `jait-backend:${userId}:${item.id}`);
      if (refresh && backend && (profile.error || profile.quotas.length === 0)) {
        profile.ollamaSetup = await getOllamaUsageSetup(backend.baseUrl);
      }
    }));
    return summary;
  }

  /**
   * Keep the newest observation of every quota window.
   *
   * A cached/local row must never outvote a newer live read (that is how the
   * modal showed "not full" while the provider was already rejecting work),
   * and a newer observation from a normal chat must not be replaced by an
   * older cached refresh result.
   */
  function mergeQuotaObservations(
    current: ProviderUsageSnapshot[],
    refreshed: ProviderUsageSnapshot[],
  ): ProviderUsageSnapshot[] {
    const merged = new Map<string, ProviderUsageSnapshot>();
    const stamp = (quota: ProviderUsageSnapshot) => new Date(quota.updatedAt).getTime() || 0;
    for (const quota of refreshed) merged.set(`${quota.accountId}:${quota.rateLimitType}`, quota);
    for (const quota of current) {
      const key = `${quota.accountId}:${quota.rateLimitType}`;
      const existing = merged.get(key);
      if (!existing || stamp(quota) > stamp(existing)) merged.set(key, quota);
    }
    return [...merged.values()];
  }

  app.get("/api/provider-usage/summary", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    reply.header("Cache-Control", "no-store");
    const { refresh: mode, profileId } = request.query as { refresh?: string; profileId?: string };
    if (profileId !== undefined && (typeof profileId !== "string" || !profileId)) {
      return reply.status(400).send({ error: "Invalid usage profile." });
    }
    if (mode === "0" && profileId === undefined) return readUsageSummary(authUser.id, false);
    // A changed account or connection must not reuse the previous configuration.
    // Only its digest is retained; credentials never enter a response/cache key.
    const settings = deps.userService?.getSettings(authUser.id);
    const keys = settings?.apiKeys ?? {};
    const fingerprint = createHash("sha256").update(JSON.stringify([
      deps.providerAccountService?.list(authUser.id), settings?.jaitBackend,
      ...["JAIT_BACKEND_INSTANCES", "OLLAMA_URL", "OLLAMA_API_KEY", "OLLAMA_SESSION_COOKIE", "OPENCODE_GO_API_KEY"]
        .map(key => keys[key]),
    ])).digest("hex");
    const cacheKey = `${authUser.id}:${fingerprint}`;
    if (profileId !== undefined) {
      const summary = await readUsageSummary(authUser.id, mode !== "0", mode === "force", profileId);
      if (!summary.profiles.length) return reply.status(404).send({ error: "Usage profile not found." });
      // A newer per-profile result supersedes the aggregate's diagnostics.
      // Individual providers still own their freshness and failure backoff.
      if (mode !== "0") usageRefreshCache.invalidate(cacheKey);
      return summary;
    }
    const refreshed = await usageRefreshCache.run(cacheKey,
      () => readUsageSummary(authUser.id, true, mode === "force"), { force: mode === "force" });
    // Always rebuild from local observations: normal chats may have supplied
    // newer quotas since the last remote refresh. Preserve refresh diagnostics.
    const current = await readUsageSummary(authUser.id, false);
    return { ...current, generatedAt: refreshed.generatedAt, profiles: current.profiles.map(profile => {
      const cached = refreshed.profiles.find(item => item.id === profile.id);
      return {
        ...profile,
        // Codex persists complete window sets. Merging would revive deleted windows.
        quotas: profile.providerType === "codex" ? profile.quotas : mergeQuotaObservations(profile.quotas, cached?.quotas ?? []),
        planType: profile.providerType === "codex" ? profile.planType : cached?.planType ?? profile.planType,
        // A live refresh is authoritative about failures: it knows whether the
        // provider rejected the call, whereas a cached row simply has no error.
        error: cached ? cached.error : profile.error,
        ollamaSetup: cached?.ollamaSetup,
      };
    }) };
  });

  app.post("/api/provider-usage/codex/:accountId/reset-credit", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!deps.providerAccountService) return reply.status(503).send({ error: "Provider accounts are unavailable" });
    const { accountId } = request.params as { accountId: string };
    const body = (request.body ?? {}) as { idempotencyKey?: unknown; creditId?: unknown };
    if (typeof body.idempotencyKey !== "string" || !body.idempotencyKey.trim() || body.idempotencyKey.length > 128) {
      return reply.status(400).send({ error: "An idempotency key is required." });
    }
    if (body.creditId != null && (typeof body.creditId !== "string" || body.creditId.length > 256)) {
      return reply.status(400).send({ error: "Invalid reset credit." });
    }
    try {
      const outcome = await deps.providerAccountService.consumeCodexResetCredit(accountId, authUser.id, {
        idempotencyKey: body.idempotencyKey.trim(),
        creditId: (body.creditId as string | null | undefined) ?? null,
      });
      return { outcome };
    } catch (error) {
      const message = error instanceof Error ? error.message : "Could not spend the reset.";
      return reply.status(message.includes("not found") ? 404 : 502).send({ error: message });
    }
  });

  app.post("/api/provider-usage/ollama/session", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!deps.userService) return reply.status(503).send({ error: "Settings are unavailable" });
    const { session } = (request.body ?? {}) as { session?: unknown };
    if (session !== null && typeof session !== "string") return reply.status(400).send({ error: "Enter an Ollama browser session." });
    let cookie: string | null = null;
    try {
      if (session !== null) {
        cookie = normalizeOllamaSession(session as string);
        await fetchOllamaSettingsUsage(cookie);
      }
    } catch (error) {
      return reply.status(400).send({ error: error instanceof Error ? error.message : "Could not verify this session. Your saved session has not changed." });
    }
    const settings = deps.userService.getSettings(authUser.id);
    const keys = { ...settings.apiKeys };
    if (cookie) keys["OLLAMA_SESSION_COOKIE"] = cookie;
    else delete keys["OLLAMA_SESSION_COOKIE"];
    deps.userService.updateSettings(authUser.id, { apiKeys: keys });
    return { ok: true };
  });

  // Validate before saving; merge on the server so unrelated settings survive.
  app.post("/api/provider-usage/ollama/api-key", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!deps.userService) return reply.status(503).send({ error: "Settings are unavailable" });
    const body = (request.body ?? {}) as { apiKey?: unknown };
    if (typeof body.apiKey !== "string" || !body.apiKey.trim() || body.apiKey.length > 4096) {
      return reply.status(400).send({ error: "Enter an Ollama Cloud API key." });
    }
    const apiKey = body.apiKey.trim();
    try {
      await fetchOllamaUsage(apiKey);
    } catch {
      return reply.status(400).send({ error: "Could not retrieve usage with this key. Check the key and connection, then try again. Your saved key has not changed." });
    }
    const settings = deps.userService.getSettings(authUser.id);
    deps.userService.updateSettings(authUser.id, { apiKeys: { ...settings.apiKeys, OLLAMA_API_KEY: apiKey } });
    return { ok: true };
  });

  app.post("/api/provider-accounts", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!deps.providerAccountService) return reply.status(503).send({ error: "Provider account service is unavailable" });
    const body = (request.body ?? {}) as { providerType?: string; label?: string; nodeId?: string };
    try {
      const nodeId = typeof body.nodeId === "string" && body.nodeId.trim() ? body.nodeId.trim() : "gateway";
      if (nodeId !== "gateway") {
        const node = ws?.getFsNodes().find((candidate) => candidate.id === nodeId && !candidate.isGateway);
        if (!node) return reply.status(404).send({ error: `Node ${nodeId} is not connected` });
        if (!node.providers?.includes(typeof body.providerType === "string" ? body.providerType : "")) {
          return reply.status(409).send({ error: `Provider ${body.providerType ?? ""} is not installed on ${node.name}` });
        }
      }
      const account = deps.providerAccountService.create(
        authUser.id,
        typeof body.providerType === "string" ? body.providerType : "",
        typeof body.label === "string" ? body.label : "",
        nodeId,
      );
      snapshotCache.invalidate();
      return reply.status(201).send({ account });
    } catch (error) {
      const message = error instanceof Error ? error.message : "Failed to create provider account";
      const status = message.includes("UNIQUE constraint") ? 409 : 400;
      return reply.status(status).send({ error: status === 409 ? "An account with this label already exists" : message });
    }
  });

  app.post("/api/provider-accounts/:id/opencode-go", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const service = deps.providerAccountService;
    if (!service) return reply.status(503).send({error: "Provider account service is unavailable"});
    const {id} = request.params as {id: string};
    if (!service.get(id, authUser.id)) return reply.status(404).send({error: "Provider account not found"});
    const body = (request.body ?? {}) as {apiKey?: unknown};
    if (typeof body.apiKey !== "string" || !body.apiKey.trim() || body.apiKey.length > 4096 || /[\r\n]/.test(body.apiKey)) {
      return reply.status(400).send({error: "Enter an OpenCode Go API key."});
    }
    try {
      service.connectOpenCodeGo(id, authUser.id, body.apiKey.trim());
      snapshotCache.invalidate();
      return {ok: true};
    } catch (error) {
      return reply.status(400).send({error: error instanceof Error ? error.message : "Could not connect OpenCode Go"});
    }
  });

  app.patch("/api/provider-accounts/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!deps.providerAccountService) return reply.status(503).send({ error: "Provider account service is unavailable" });
    const { id } = request.params as { id: string };
    const body = (request.body ?? {}) as { label?: string };
    try {
      const account = await deps.providerAccountService.rename(id, authUser.id, typeof body.label === "string" ? body.label : "");
      if (!account) return reply.status(404).send({ error: "Provider account not found" });
      snapshotCache.invalidate();
      return { account };
    } catch (error) {
      const message = error instanceof Error ? error.message : "Failed to rename provider account";
      const status = message.includes("UNIQUE constraint") ? 409 : 400;
      return reply.status(status).send({ error: status === 409 ? "An account with this label already exists" : message });
    }
  });

  app.delete("/api/provider-accounts/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!deps.providerAccountService) return reply.status(503).send({ error: "Provider account service is unavailable" });
    const { id } = request.params as { id: string };
    const existingAccount = deps.providerAccountService.get(id, authUser.id);
    if (existingAccount && existingAccount.nodeId !== "gateway" && ws) {
      await ws.proxyProviderOp(existingAccount.nodeId, "delete-account", {
        providerId: existingAccount.id,
        providerType: existingAccount.providerType,
      }, 90_000).catch(() => {});
    }
    const deleted = await deps.providerAccountService.delete(id, authUser.id);
    if (!deleted) return reply.status(404).send({ error: "Provider account not found" });
    if (deps.userService?.getSettings(authUser.id).chatProvider === id) {
      deps.userService.updateSettings(authUser.id, { chatProvider: "jait" });
    }
    snapshotCache.invalidate();
    return { ok: true };
  });

  /**
   * List available providers.
   *
   * `providers` is the single authoritative list: every entry — gateway-hosted
   * or living on a connected node — carries the `nodeId`/`nodeName` of the
   * device it runs on. Clients scope by that field rather than cross-referencing
   * node capability lists, which used to mix provider *types* with account ids.
   *
   * `remoteProviders` is the same data grouped per node, kept for the settings
   * screen and older clients.
   */
  app.get("/api/providers", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    // `?fresh=1` forces a synchronous re-probe (used by explicit UI refresh).
    const fresh = (request.query as { fresh?: string } | undefined)?.fresh;
    const force = fresh === "1" || fresh === "true";
    const accounts = deps.providerAccountService?.list(authUser.id) ?? [];
    const accountById = new Map(accounts.map((account) => [account.id, account]));
    const gatewayProvidersRequest = snapshotCache.get(force).then((providers) => providers
      .filter((provider) => providerRegistry.isVisibleTo(provider.id, authUser.id))
      .filter((provider) => (accountById.get(provider.id)?.nodeId ?? "gateway") === "gateway")
      .map((provider): ProviderInfoPayload => {
        const update = providerUpdateChecksEnabled
          ? providerUpdates.cachedStatus(provider.providerType ?? provider.id)
          : null;
        const icon = deps.providerAccountService?.getType(provider.providerType ?? provider.id)?.icon;
        return {
          ...provider,
          ...(update ? { update } : {}),
          ...(icon ? { icon } : {}),
          nodeId: "gateway",
          nodeName: GATEWAY_NODE_NAME,
        };
      }));

    const remoteProvidersRequest = ws ? Promise.all(ws.getFsNodes().filter((node) => !node.isGateway).map(async (node): Promise<RemoteProviderPayload> => {
      const nodeAccounts = accounts.filter((account) => account.nodeId === node.id);
      const providerStatuses = await Promise.all(nodeAccounts.map(async (account) => {
        const status = await ws.proxyProviderOp<ProviderAuthStatus>(node.id, "auth-status", {
          providerId: account.id,
          providerType: account.providerType,
        }, REMOTE_LIST_AUTH_TIMEOUT_MS).catch((error: unknown) => ({
          authenticated: null,
          detail: error instanceof Error ? error.message : "Unable to check account",
        }));
        const update = getCachedRemoteUpdateStatus(node.id, account.id, account.providerType);
        const accountType = deps.providerAccountService?.getType(account.providerType);
        return {
          id: account.id,
          providerType: account.providerType,
          name: `${accountType?.name ?? account.providerType}: ${account.label}`,
          installed: node.providers?.includes(account.providerType) ?? false,
          authenticated: status.authenticated,
          detail: status.detail,
          ...(accountType?.icon ? { icon: accountType.icon } : {}),
          ...(update ? { update } : {}),
        };
      }));
      return {
        nodeId: node.id,
        nodeName: node.name,
        platform: node.platform,
        providers: ["jait", ...providerStatuses.filter((status) => status.installed && status.authenticated === true).map((status) => status.id)],
        availableProviderTypes: node.providers ?? [],
        providerStatuses,
      };
    })) : Promise.resolve([]);
    const [gatewayProviders, remoteProviders] = await Promise.all([gatewayProvidersRequest, remoteProvidersRequest]);
    const nodeProviders = remoteProviders.flatMap((node) => (node.providerStatuses ?? []).map((status): ProviderInfoPayload => ({
      id: status.id,
      providerType: status.providerType,
      name: status.name ?? status.id,
      description: status.detail ?? `Runs on ${node.nodeName}`,
      installed: status.installed,
      available: status.installed && status.authenticated === true,
      unavailableReason: !status.installed
        ? `Not installed on ${node.nodeName}`
        : status.authenticated === false
          ? `Login required on ${node.nodeName}`
          : status.authenticated === null
            ? status.detail ?? `Unable to check this account on ${node.nodeName}`
            : undefined,
      modes: ["full-access", "supervised"],
      auth: {
        login: true,
        logout: status.authenticated === true,
        deviceCode: true,
        authenticated: status.authenticated,
        detail: status.detail,
      },
      ...(status.update ? { update: status.update } : {}),
      ...(status.icon ? { icon: status.icon } : {}),
      nodeId: node.nodeId,
      nodeName: node.nodeName,
    })));

    const recentUsage = new Map(deps.sessionService?.recentProviderUsage(authUser.id).map(row => [row.providerId, row.replies]));
    return {
      providers: [...gatewayProviders, ...nodeProviders].map(provider => ({
        ...provider, recentReplies: recentUsage.get(provider.id) ?? 0,
      })),
      remoteProviders,
    };
  });

  /** Install the latest supported CLI release on the provider's owning device. */
  app.post("/api/providers/:id/update", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const { id } = request.params as { id: string };
    const account = deps.providerAccountService?.get(id, authUser.id) ?? null;
    const provider = providerRegistry.getForUser(id as ProviderId, authUser.id);
    if (!account && !provider) return reply.status(404).send({ error: `Unknown provider: ${id}` });
    const providerType = account?.providerType ?? provider?.providerType ?? id;
    const nodeId = account?.nodeId ?? "gateway";
    if (!providerUpdates.supports(providerType)) {
      return reply.status(404).send({ error: `Updates are not supported for provider ${providerType}` });
    }

    try {
      if (nodeId !== "gateway") {
        if (!ws) return reply.status(503).send({ error: "Remote provider routing is unavailable" });
        const result = await ws.proxyProviderOp<ProviderUpdateInfo>(
          nodeId,
          "update",
          { providerId: id, providerType },
          5 * 60_000,
        );
        remoteUpdateCache.set(`${nodeId}:${providerType}`, {
          value: result,
          nextCheckAt: Date.now() + REMOTE_UPDATE_CACHE_TTL_MS,
        });
        return result;
      }
      return await providerUpdates.update(providerType);
    } catch (error) {
      return reply.status(500).send({ error: error instanceof Error ? error.message : "Provider update failed" });
    }
  });

  /** Get provider auth status */
  app.get("/api/providers/:id/auth/status", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const { id } = request.params as { id: string };
    const provider = resolveProvider(id, authUser.id);
    if (!provider) return reply.status(404).send({ error: `Unknown provider: ${id}` });
    if (!provider.getAuthStatus) {
      return reply.status(501).send({ error: `Provider ${id} does not support auth status` });
    }
    return provider.getAuthStatus();
  });

  const loginChecks = new Map<string, AbortController>();
  const loginTerminalOwners = new WeakMap<ProviderLoginTerminal, { userId: string; reported: boolean }>();
  const loginKey = (userId: string, providerId: string) => JSON.stringify([userId, providerId]);
  app.addHook("onClose", async () => {
    for (const check of loginChecks.values()) check.abort();
    loginChecks.clear();
  });

  function watchProviderLogin(userId: string, id: string) {
    if (!ws) return;
    const key = loginKey(userId, id);
    loginChecks.get(key)?.abort();
    const controller = new AbortController();
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(10 * 60_000)]);
    loginChecks.set(key, controller);
    let timer: ReturnType<typeof setTimeout>;
    signal.addEventListener("abort", () => {
      clearTimeout(timer);
      if (loginChecks.get(key) === controller) loginChecks.delete(key);
    }, { once: true });
    const check = async () => {
      const provider = resolveProvider(id, userId);
      if (!provider?.getAuthStatus) { controller.abort(); return; }
      let authenticated = false;
      try { authenticated = (await provider.getAuthStatus()).authenticated === true; } catch { /* Retry during the login window. */ }
      if (signal.aborted) return;
      if (authenticated) {
        snapshotCache.invalidate();
        ws.broadcastToUser(userId, {
          type: "provider.auth.changed", sessionId: "", timestamp: new Date().toISOString(), payload: { providerId: id },
        });
        controller.abort();
        return;
      }
      timer = setTimeout(() => void check(), 2000);
      timer.unref?.();
    };
    void check();
  }

  /** Start provider login */
  app.post("/api/providers/:id/auth/login", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const { id } = request.params as { id: string };
    const provider = resolveProvider(id, authUser.id);
    if (!provider) return reply.status(404).send({ error: `Unknown provider: ${id}` });
    if (!provider.startLogin) {
      return reply.status(501).send({ error: `Provider ${id} does not support login` });
    }
    const result = await provider.startLogin();
    // Auth state is about to change — drop the cached snapshot so the next
    // `/api/providers` reflects the login instead of serving a stale probe.
    snapshotCache.invalidate();
    if (!result.ok && result.status === "unsupported") {
      return reply.status(501).send(result);
    }
    if (!result.ok) {
      return reply.status(500).send(result);
    }
    if (result.terminalId) {
      const terminal = provider.getLoginTerminal?.(result.terminalId);
      if (terminal) loginTerminalOwners.set(terminal, { userId: authUser.id, reported: false });
    } else {
      watchProviderLogin(authUser.id, id);
    }
    return result;
  });

  app.route<{
    Params: { id: string; terminalId: string };
    Querystring: { cursor?: string };
    Body: { data?: unknown; cols?: unknown; rows?: unknown };
  }>({
    method: ["GET", "POST", "DELETE"],
    url: "/api/providers/:id/auth/login/terminal/:terminalId",
    bodyLimit: 64 * 1024,
    async handler(request, reply) {
      const authUser = await requireAuth(request, reply, config.jwtSecret);
      if (!authUser) return;
      const { id, terminalId } = request.params;
      const terminal = resolveProvider(id, authUser.id)?.getLoginTerminal?.(terminalId);
      const owner = terminal && loginTerminalOwners.get(terminal);
      reply.header("Cache-Control", "no-store");
      if (!terminal || owner?.userId !== authUser.id) {
        return reply.status(404).send({ error: "OpenCode login is no longer available. Start a new login to try again." });
      }

      if (request.method === "DELETE") {
        terminal.close();
        loginTerminalOwners.delete(terminal);
        return reply.status(204).send();
      }
      if (request.method === "POST") {
        const { data, cols, rows } = request.body ?? {};
        if (typeof data === "string" && data.length > 0 && data.length <= 8192) {
          terminal.write(data);
        } else if (typeof cols === "number" && Number.isInteger(cols) && cols >= 16 && cols <= 240
            && typeof rows === "number" && Number.isInteger(rows) && rows >= 5 && rows <= 80) {
          terminal.resize(cols, rows);
        } else {
          return reply.status(400).send({ error: "Invalid login terminal input." });
        }
        return reply.status(204).send();
      }

      const cursor = Number(request.query.cursor ?? 0);
      if (!Number.isSafeInteger(cursor) || cursor < 0) {
        return reply.status(400).send({ error: "Invalid login terminal cursor." });
      }
      const update = terminal.read(cursor);
      if (update.status === "completed" && !owner.reported) {
        owner.reported = true;
        snapshotCache.invalidate();
        ws?.broadcastToUser(authUser.id, {
          type: "provider.auth.changed", sessionId: "", timestamp: new Date().toISOString(), payload: { providerId: id },
        });
      }
      return update;
    },
  });

  /** Send code input to running login process (reverse device-code / browser-callback flow) */
  app.post("/api/providers/:id/auth/login/input", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const { id } = request.params as { id: string };
    const { code } = (request.body ?? {}) as { code?: string };
    if (!code || typeof code !== "string" || !code.trim()) {
      return reply.status(400).send({ error: "Missing or empty code" });
    }

    const provider = resolveProvider(id, authUser.id);
    if (!provider) return reply.status(404).send({ error: `Unknown provider: ${id}` });
    if (!provider.sendLoginInput) {
      return reply.status(501).send({ error: `Provider ${id} does not support code input` });
    }

    provider.sendLoginInput(code.trim());
    return { ok: true };
  });

  /** Log out provider */
  app.post("/api/providers/:id/auth/logout", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const { id } = request.params as { id: string };
    const provider = resolveProvider(id, authUser.id);
    if (!provider) return reply.status(404).send({ error: `Unknown provider: ${id}` });
    if (!provider.logout) {
      return reply.status(501).send({ error: `Provider ${id} does not support logout` });
    }
    loginChecks.get(loginKey(authUser.id, id))?.abort();
    const result = await provider.logout();
    snapshotCache.invalidate();
    if (!result.ok && result.status === "unsupported") {
      return reply.status(501).send(result);
    }
    if (!result.ok) {
      return reply.status(500).send(result);
    }
    return result;
  });

  /**
   * Probe a self-hosted OmniRoute router.
   *
   * OmniRoute is a service the user runs themselves, so the single most common
   * failure is simply "it isn't up" — and without a probe that only surfaces as
   * an empty model group or a raw ECONNREFUSED mid-chat. This answers the one
   * question the settings UI needs: can the gateway reach it, and how many
   * models does it serve?
   *
   * Runs from the gateway on purpose: the browser may sit on a different host,
   * so a client-side fetch would test the wrong network path.
   */
  app.post("/api/providers/omniroute/test", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const body = (request.body as Record<string, unknown> | undefined) ?? {};
    const settings = deps.userService?.getSettings(authUser.id);
    const apiKeys = settings?.apiKeys ?? {};

    const rawBaseUrl = normalizeJaitBackendBaseUrl(
      typeof body.base_url === "string" && body.base_url.trim()
        ? body.base_url.trim()
        : (apiKeys["OMNIROUTE_BASE_URL"]?.trim() || config.omnirouteBaseUrl),
    );
    const apiKey = typeof body.api_key === "string" && body.api_key.trim()
      ? body.api_key.trim()
      : (apiKeys["OMNIROUTE_API_KEY"]?.trim() || config.omnirouteApiKey);

    let modelsUrl: string;
    try {
      modelsUrl = `${new URL(rawBaseUrl).toString().replace(/\/+$/, "")}/models`;
    } catch {
      return reply.status(400).send({ ok: false, error: `Not a valid URL: ${rawBaseUrl}` });
    }

    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), OMNIROUTE_PROBE_TIMEOUT_MS);
    const startedAt = Date.now();
    try {
      const res = await fetch(modelsUrl, {
        headers: apiKey ? { Authorization: `Bearer ${apiKey}` } : {},
        signal: controller.signal,
      });
      const latencyMs = Date.now() - startedAt;
      if (!res.ok) {
        return {
          ok: false,
          baseUrl: rawBaseUrl,
          latencyMs,
          error: res.status === 401
            ? "The router answered 401 — the configured OMNIROUTE_API_KEY was rejected. Clear it to use the keyless free tier."
            : `The router answered HTTP ${res.status}.`,
        };
      }
      const data = (await res.json()) as { data?: Array<{ id?: string }> };
      const ids = (data.data ?? []).map((m) => m.id).filter((id): id is string => Boolean(id));
      return {
        ok: true,
        baseUrl: rawBaseUrl,
        latencyMs,
        modelCount: ids.length,
        // A couple of concrete ids make it obvious the catalogue is real.
        sampleModels: ids.slice(0, 3),
        authenticated: Boolean(apiKey),
      };
    } catch (error) {
      const err = error as { name?: string; message?: string; cause?: { code?: string } };
      const aborted = err?.name === "AbortError" || err?.name === "TimeoutError";
      // Runtimes word transport failures differently ("fetch failed" on Node,
      // "Unable to connect…" on Bun). Lead with our own sentence and append the
      // underlying detail only when it adds something.
      const detail = err?.cause?.code ?? err?.message?.replace(/[.?!]+$/, "");
      return {
        ok: false,
        baseUrl: rawBaseUrl,
        latencyMs: Date.now() - startedAt,
        error: aborted
          ? `No response within ${OMNIROUTE_PROBE_TIMEOUT_MS / 1000}s. Is the router running and reachable from the gateway?`
          : `Could not reach the router — start it, or correct the base URL.${detail ? ` (${detail})` : ""}`,
      };
    } finally {
      clearTimeout(timeout);
    }
  });

  /**
   * Probe any Jait backend (OpenAI, OpenRouter, Ollama, Gemini, Anthropic,
   * Grok, Perplexity, Moonshot, Kimi, ...) by hitting its OpenAI-compatible
   * `/models` endpoint. This is the generic counterpart to the OmniRoute
   * probe above and backs the per-instance "Test connection" buttons.
   */
  app.post("/api/providers/backend/test", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const body = (request.body as Record<string, unknown> | undefined) ?? {};

    const backend = typeof body.backend === "string" ? body.backend.trim() : "";
    if (!isJaitBackend(backend)) {
      return reply.status(400).send({ ok: false, error: `Unknown backend type: ${backend || "(empty)"}` });
    }
    const rawBaseUrl = normalizeJaitBackendBaseUrl(
      typeof body.base_url === "string" && body.base_url.trim()
        ? body.base_url.trim()
        : JAIT_BACKEND_DEFAULT_URLS[backend],
      backend,
    );
    const apiKey = typeof body.api_key === "string" ? body.api_key.trim() : "";
    const model = typeof body.model === "string" && body.model.trim() ? body.model.trim() : "";

    if (backend === "opencode-go" && !apiKey) {
      return reply.status(400).send({ ok: false, error: "Enter your OpenCode Go API key before testing." });
    }

    const isOllama = backend === "ollama";
    let modelsUrl: string;
    try {
      // Ollama exposes its catalogue at /api/tags, not the OpenAI /models path.
      modelsUrl = `${new URL(rawBaseUrl).toString().replace(/\/+$/, "")}${isOllama ? "/api/tags" : "/models"}`;
    } catch {
      return reply.status(400).send({ ok: false, error: `Not a valid URL: ${rawBaseUrl}` });
    }

    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), OMNIROUTE_PROBE_TIMEOUT_MS);
    const startedAt = Date.now();
    try {
      const res = await fetch(modelsUrl, {
        headers: apiKey ? { Authorization: `Bearer ${apiKey}` } : {},
        signal: controller.signal,
      });
      const latencyMs = Date.now() - startedAt;
      if (!res.ok) {
        return {
          ok: false,
          backend,
          baseUrl: rawBaseUrl,
          latencyMs,
          error: res.status === 401 || res.status === 403
            ? "The endpoint answered with an auth error — the API key was rejected or missing."
            : res.status === 404
              ? `The endpoint answered HTTP 404 for ${modelsUrl} — no model catalogue there. Self-hosted OpenAI-compatible servers (vLLM, llama.cpp, LM Studio) usually serve it under /v1.`
              : `The endpoint answered HTTP ${res.status}.`,
        };
      }
      const data = (await res.json()) as { data?: Array<{ id?: string }>; models?: Array<{ name?: string }> };
      const ids = isOllama
        ? (data.models ?? []).map((m) => m.name).filter((id): id is string => Boolean(id))
        : (data.data ?? []).map((m) => m.id).filter((id): id is string => Boolean(id));
      if (backend === "opencode-go") {
        const probeModel = model || (ids.includes("glm-5.2") ? "glm-5.2" : ids[0]);
        if (!probeModel) return { ok: false, error: "OpenCode Go returned no models." };
        if (model && !ids.includes(model)) return { ok: false, error: `OpenCode Go does not offer model "${model}".` };
        // Go's catalogue is public. Only inference verifies a subscription key.
        await callJaitLlmCompletion({backend, openaiApiKey: apiKey, openaiBaseUrl: rawBaseUrl, openaiModel: probeModel, contextWindow: 128000},
          [{role: "user", content: "This is a coding-agent connection test. Reply with OK only, without analysis."}],
          {maxTokens: 512, signal: controller.signal});
      }
      return {
        ok: true,
        backend,
        baseUrl: rawBaseUrl,
        latencyMs: Date.now() - startedAt,
        modelCount: ids.length,
        sampleModels: ids.slice(0, 3),
        authenticated: Boolean(apiKey),
        ...(model ? { modelPresent: ids.includes(model) } : {}),
      };
    } catch (error) {
      const err = error as { name?: string; message?: string; cause?: { code?: string } };
      const aborted = err?.name === "AbortError" || err?.name === "TimeoutError";
      const detail = err?.cause?.code ?? err?.message?.replace(/[.?!]+$/, "");
      return {
        ok: false,
        backend,
        baseUrl: rawBaseUrl,
        latencyMs: Date.now() - startedAt,
        error: aborted
          ? `No response within ${OMNIROUTE_PROBE_TIMEOUT_MS / 1000}s. Is the service running and reachable from the gateway?`
          : `Could not reach the service.${detail ? ` (${detail})` : ""}`,
      };
    } finally {
      clearTimeout(timeout);
    }
  });

  /** Drop the in-memory model catalogues so the next fetch hits the router fresh. */
  app.post("/api/providers/models/reset", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    resetModelFetcherCaches();
    for (const provider of providerRegistry.list()) {
      if (providerRegistry.isVisibleTo(provider.id, authUser.id)) provider.resetModels?.();
    }
    return { ok: true };
  });

  /** List models for a specific provider */
  app.get("/api/providers/:id/models", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const { id } = request.params as { id: string };
    // The provider account itself decides where models come from. The `nodeId`
    // query param is only a hint from older clients: honouring it caused a hard
    // 404 whenever the open project's device disagreed with the selected
    // provider's device (e.g. a gateway account selected inside a remote
    // project), which surfaced as "models failed to load".
    const account = id === "jait" ? null : deps.providerAccountService?.get(id, authUser.id) ?? null;
    const providerNodeId = account?.nodeId ?? "gateway";

    if (account && providerNodeId !== "gateway") {
      if (!ws) return reply.status(503).send({ error: "Remote provider routing is unavailable" });
      const node = ws.getFsNodes().find((candidate) => candidate.id === providerNodeId);
      if (!node) return reply.status(404).send({ error: `The device hosting ${account.label} is not connected` });

      const remoteProvider = new RemoteCliProvider(ws, node.id, account.id, account.providerType);
      try {
        if (!await remoteProvider.checkAvailability()) {
          return reply.status(409).send({ error: remoteProvider.info.unavailableReason ?? `Provider ${id} is unavailable on ${node.name}` });
        }
        return { models: await remoteProvider.listModels() };
      } catch (err) {
        return reply.status(500).send({ error: err instanceof Error ? err.message : "Failed to list models" });
      }
    }

    const provider = providerRegistry.getForUser(id as ProviderId, authUser.id);
    if (!provider) {
      return reply.status(404).send({ error: `Unknown provider: ${id}` });
    }

    if (!provider.listModels) {
      return { models: [] };
    }

    try {
      let models = await provider.listModels();

      // For jait provider, return models from ALL configured backends, grouped
      if (id === "jait" && deps.userService) {
        reply.header("Cache-Control", "no-store");
        const { refresh } = request.query as { refresh?: string };
        const settings = deps.userService.getSettings(authUser.id);
        const userApiKeys = settings.apiKeys ?? {};
        const jaitBackend = settings.jaitBackend || "openai";

        models = await listJaitModels({
          config,
          apiKeys: userApiKeys,
          fallbackModels: models,
          includeCloud: true,
          refreshOllama: refresh === "true",
        });

        // Prepend recent models (if they exist in the full list)
        const recentIds = settings.recentModels ?? [];
        if (recentIds.length > 0) {
          const modelMap = new Map(models.map((m) => [m.id, m]));
          const recents = recentIds
            .filter((rid) => modelMap.has(rid))
            .map((rid) => ({ ...modelMap.get(rid)!, isRecent: true }));
          return { models, currentBackend: jaitBackend, recentModels: recents.slice(0, 5).map((r) => r.id) };
        }

        return { models, currentBackend: jaitBackend };
      }

      return { models };
    } catch (err) {
      return reply.status(500).send({ error: err instanceof Error ? err.message : "Failed to list models" });
    }
  });

  app.log.info("Provider routes registered at /api/providers");
}
