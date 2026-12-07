/** Provider-account subscription usage shown by the avatar Usage modal. */

import type { OllamaUsageSetup } from "@jait/shared";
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
  ollamaSetup?: OllamaUsageSetup;
  quotas: ProviderUsageSnapshot[];
  error: string | null;
}

export interface UsageSummaryPayload {
  generatedAt: string;
  profiles: UsageProfile[];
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
        account.providerType === "claude-code"
          ? "Claude Code"
          : account.providerType === "codex"
            ? "Codex"
            : account.providerType === "antigravity-acp"
              ? "Google Antigravity"
              : account.providerType,
      profileLabel: account.label,
      locationLabel: account.nodeId === "gateway" ? "Gateway profile" : "Remote profile",
      nodeId: account.nodeId,
      nodeName: account.nodeId === "gateway" ? "Gateway" : options.nodeNames?.get(account.nodeId) ?? account.nodeId,
      planType,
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
      quotas: quotas.filter((quota) => quota.accountId === backend.quotaAccountId),
      error: quotaErrors[backend.quotaAccountId] ?? null,
    });
  }

  return {
    generatedAt: new Date().toISOString(),
    profiles,
  };
}
