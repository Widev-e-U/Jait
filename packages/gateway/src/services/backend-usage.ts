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

type Result = { account?: OllamaCloudAccount; error?: Error };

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
export function backendUsageRefresher(usage?: ProviderUsageService) {
  if (!usage) return createBackendUsageRefresher();
  let refresher = refreshers.get(usage);
  if (!refresher) {
    refresher = createBackendUsageRefresher(usage);
    refreshers.set(usage, refresher);
  }
  return refresher;
}
