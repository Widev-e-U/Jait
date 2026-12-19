/** Provider-account subscription usage shown by the avatar Usage modal. */

import type { OllamaUsageSetup } from "@jait/shared";
import type { OpenRouterKeyUsage } from "./backend-usage.js";
import type { ProviderUsageSnapshot } from "./provider-usage.js";

export interface UsageProfile {
  id: string;
  providerType: string;
  providerLabel: string;
  profileLabel: string;
  locationLabel: string;
  nodeId: string;
  nodeName: string;
  /** Signed-in account behind the profile (e.g. an Ollama Cloud email), when known. */
  accountLabel?: string | null;
  /** Subscription plan reported by the provider, when known. */
  planType?: string | null;
  /** Registry-advertised logo for this provider type, when one is known. */
  iconUrl?: string | null;
  /**
   * Whether the gateway can read subscription quota for this provider type.
   * False means the provider exposes no quota to Jait, so empty quotas are
   * final — not a missing or failed refresh.
   */
  usageSupported?: boolean;
  ollamaSetup?: OllamaUsageSetup;
  openRouterKeyUsage?: OpenRouterKeyUsage;
  quotas: ProviderUsageSnapshot[];
  error: string | null;
}

export interface UsageSummaryPayload {
  generatedAt: string;
  profiles: UsageProfile[];
}

const KNOWN_PROVIDER_LABELS: Record<string, string> = {
  "claude-code": "Claude Code",
  codex: "Codex",
  "antigravity-acp": "Google Antigravity",
  muse: "Muse Code",
  "muse-code": "Muse Code",
};

/**
 * Human label for a provider type with no curated/definition name, so future
 * providers read as "Junie" or "Foo Bar" instead of their raw type id.
 */
export function humanizeProviderType(providerType: string): string {
  const known = KNOWN_PROVIDER_LABELS[providerType];
  if (known) return known;
  const cleaned = providerType.replace(/-acp$/i, "");
  const label = cleaned
    .split(/[-_]+/)
    .filter(Boolean)
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(" ");
  return label || providerType;
}

export function summarizeProviderUsage(
  accounts: Array<{
    id: string;
    providerType: string;
    label: string;
    nodeId: string;
  }>,
  quotas: ProviderUsageSnapshot[],
  options: {
    jaitBackendProfiles?: Array<{
      id: string;
      providerType: string;
      providerLabel: string;
      profileLabel: string;
      quotaAccountId: string;
      accountLabel?: string | null;
      planType?: string | null;
    }>;
    quotaErrors?: Record<string, string>;
    nodeNames?: ReadonlyMap<string, string>;
    /** Display name per provider type from the loaded provider definitions. */
    providerTypeLabels?: ReadonlyMap<string, string>;
    /** Registry logo URL per provider type from the loaded definitions. */
    providerTypeIcons?: ReadonlyMap<string, string>;
    /** Provider types the gateway can refresh quota for without a turn. */
    usageSupportedTypes?: ReadonlySet<string>;
  } = {},
): UsageSummaryPayload {
  const quotaErrors = options.quotaErrors ?? {};
  const profiles: UsageProfile[] = accounts.map((account) => {
    let accountQuotas = quotas.filter((quota) => quota.accountId === account.id);
    // Older databases may still contain windows from multiple Codex plans.
    // Use the newest reported plan until a successful live read replaces the set.
    const planType = account.providerType === "codex"
      ? accountQuotas.reduce<ProviderUsageSnapshot | undefined>((latest, quota) =>
        quota.planType && (!latest || quota.updatedAt > latest.updatedAt) ? quota : latest, undefined)?.planType ?? null
      : accountQuotas.find((quota) => quota.planType)?.planType ?? null;
    if (account.providerType === "codex" && planType) {
      accountQuotas = accountQuotas.filter((quota) => !quota.planType || quota.planType === planType);
    }
    return {
      id: account.id,
      providerType: account.providerType,
      providerLabel:
        accountQuotas.some(quota => quota.providerType === "opencode-go") ? "OpenCode Go" :
        KNOWN_PROVIDER_LABELS[account.providerType] ??
        options.providerTypeLabels?.get(account.providerType) ??
        humanizeProviderType(account.providerType),
      profileLabel: account.label,
      locationLabel: account.nodeId === "gateway" ? "Gateway profile" : "Remote profile",
      nodeId: account.nodeId,
      nodeName: account.nodeId === "gateway" ? "Gateway" : options.nodeNames?.get(account.nodeId) ?? account.nodeId,
      planType,
      iconUrl: options.providerTypeIcons?.get(account.providerType) ?? null,
      usageSupported: options.usageSupportedTypes?.has(account.providerType) ?? false,
      quotas: accountQuotas,
      error: quotaErrors[account.id] ?? null,
    };
  });

  for (const backend of options.jaitBackendProfiles ?? []) {
    profiles.push({
      id: backend.id,
      providerType: backend.providerType,
      providerLabel: backend.providerLabel,
      profileLabel: backend.profileLabel,
      locationLabel: "Jait backend",
      nodeId: "gateway",
      nodeName: "Gateway",
      accountLabel: backend.accountLabel ?? null,
      planType: backend.planType ?? null,
      iconUrl: options.providerTypeIcons?.get(backend.providerType) ?? null,
      // Backend profiles are built by the route, which only adds them when it
      // has a live quota fetcher for them (Ollama, OpenCode Go).
      usageSupported: true,
      quotas: quotas.filter((quota) => quota.accountId === backend.quotaAccountId),
      error: quotaErrors[backend.quotaAccountId] ?? null,
    });
  }

  return {
    generatedAt: new Date().toISOString(),
    profiles,
  };
}
