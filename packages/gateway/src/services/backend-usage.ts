import { createHash } from "node:crypto";
import { normalizeJaitBackendBaseUrl } from "@jait/shared";
import { fetchSignedInOllamaUsage } from "./ollama-device-auth.js";
import { describeOllamaUsageGap, fetchOllamaUsage, OllamaUsageError, probeOllamaAccount, type OllamaCloudAccount } from "./provider-quota-fetchers.js";
import type { ProviderUsageService } from "./provider-usage.js";
import { fetchOllamaSettingsUsage, fetchOpenCodeGoUsage } from "./subscription-usage-fetchers.js";
import { UsageRateLimitError, UsageRefreshCache } from "./usage-refresh-cache.js";

export function isOllamaCloudUrl(raw: string): boolean {
  try {
    const { protocol, hostname } = new URL(normalizeJaitBackendBaseUrl(raw, "ollama"));
    return protocol === "https:" && (hostname === "ollama.com" || hostname.endsWith(".ollama.com"));
  } catch {
    return false;
  }
}

export interface OpenRouterKeyUsage {
  usage: number;
  limitRemaining: number | null;
}

type Result = { openRouterKeyUsage?: OpenRouterKeyUsage; account?: OllamaCloudAccount; error?: Error };

function createBackendUsageRefresher(usage?: ProviderUsageService) {
  const cache = new UsageRefreshCache<Result>();
  async function run(id: string, force: boolean, configuration: unknown[], load: () => Promise<Result>): Promise<Result> {
    const digest = createHash("sha256").update(JSON.stringify(configuration)).digest("hex");
    try {
      return await cache.run(`${id}:${digest}`, load, {
        force,
        failed: (value) => Boolean(value.error),
        retryAt: (value) => value.error instanceof UsageRateLimitError ? value.error.retryAt : undefined,
      });
    } catch (error) {
      return { error: error instanceof Error ? error : new Error("Usage refresh failed") };
    }
  }
  return {
    ollama(id: string, backend: { baseUrl: string; apiKey?: string }, apiKeys: Record<string, string>, force = false) {
      const cloud = isOllamaCloudUrl(backend.baseUrl);
      const backendApiKey = backend.apiKey?.trim();
      // A Cloud backend can use its own key. A daemon can use its device login.
      const explicitCloudApiKey = apiKeys["OLLAMA_API_KEY"]?.trim();
      const usageApiKey = explicitCloudApiKey || (cloud ? backendApiKey : undefined);
      const sessionCookie = apiKeys["OLLAMA_SESSION_COOKIE"];
      return run(id, force, ["ollama", backend.baseUrl, usageApiKey, sessionCookie], async () => {
        const probe = await probeOllamaAccount({ baseUrl: backend.baseUrl, apiKey: cloud ? usageApiKey : undefined });
        if (probe.rateLimitError) throw probe.rateLimitError;
        const account = probe.account ?? undefined;
        if (!usage) return { account };
        const failureHint = describeOllamaUsageGap({ baseUrl: backend.baseUrl, cloud, probe });
        if (!sessionCookie && !usageApiKey && !account) return { error: new Error(failureHint) };
        try {
          const snapshot = usageApiKey
            ? await fetchOllamaUsage(usageApiKey)
            : account
              ? await fetchSignedInOllamaUsage(backend.baseUrl, account)
              : await fetchOllamaSettingsUsage(sessionCookie!);
          usage.recordOllamaUsage(id, snapshot, account?.plan ?? null, account?.email ?? account?.name ?? null);
          return { account };
        } catch (error) {
          if (error instanceof OllamaUsageError && error.status === 401 && usageApiKey) {
            return { account, error: new Error("Ollama rejected this API key. Re-enter a valid Ollama Cloud key for this backend.") };
          }
          if (error instanceof OllamaUsageError && error.status === 404) return { account, error: new Error(failureHint) };
          return { account, error: error instanceof Error ? error : new Error("Ollama usage refresh failed") };
        }
      });
    },
    async openRouter(id: string, key: string | undefined, force = false): Promise<Result> {
      if (!key) return { error: new Error("Connect an OpenRouter API key to load key usage.") };
      return run(id, force, ["openrouter", key], async () => {
        const response = await fetch("https://openrouter.ai/api/v1/key", {
          headers: { Authorization: `Bearer ${key}` },
          redirect: "error",
          signal: AbortSignal.timeout(2_000),
        });
        if (response.status === 429) throw new UsageRateLimitError("OpenRouter", response.headers.get("Retry-After"));
        if (!response.ok) throw new Error(`OpenRouter could not report key usage (HTTP ${response.status}).`);
        const { data } = await response.json() as { data?: Record<string, unknown> };
        if (!data || typeof data.usage !== "number" || !Number.isFinite(data.usage)
          || (data.limit_remaining !== null && (typeof data.limit_remaining !== "number" || !Number.isFinite(data.limit_remaining)))) {
          throw new Error("OpenRouter returned incomplete key usage.");
        }
        if (typeof data.expires_at === "string" && Date.parse(data.expires_at) <= Date.now()) {
          throw new Error("This OpenRouter API key has expired.");
        }
        if (data.is_management_key === true || data.is_provisioning_key === true) {
          throw new Error("OpenRouter inference requires a standard API key.");
        }
        return { openRouterKeyUsage: { usage: data.usage, limitRemaining: data.limit_remaining } };
      });
    },
    async openCodeGo(id: string, key: string | undefined, force = false): Promise<Result> {
      if (!key) return { error: new Error("Connect OpenCode Go in Settings to load subscription usage.") };
      return run(id, force, ["opencode-go", key], async () => {
        usage?.recordOpenCodeGoUsage(id, await fetchOpenCodeGoUsage(key));
        return {};
      });
    },
  };
}

const refreshers = new WeakMap<ProviderUsageService, ReturnType<typeof createBackendUsageRefresher>>();

// Settings and Auto share one refresh and backoff per configured account.
const transientRefresher = createBackendUsageRefresher();

export function backendUsageRefresher(usage?: ProviderUsageService) {
  if (!usage) return transientRefresher;
  let refresher = refreshers.get(usage);
  if (!refresher) {
    refresher = createBackendUsageRefresher(usage);
    refreshers.set(usage, refresher);
  }
  return refresher;
}
