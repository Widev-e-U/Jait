/**
 * Quota-aware dispatch: a ready task waits while every connected account of its
 * provider reports an exhausted limit window that has not reset yet. Providers
 * without connected accounts or usage data are treated as available, so missing
 * data never blocks a run. The check is cached briefly, because the scheduler
 * asks on every pump.
 */
import type { ProviderUsageSnapshot } from "../provider-usage.js";

export interface QuotaSources {
  /** Connected provider accounts of the owner. */
  listAccounts(userId: string): Array<{ id: string; providerType: string }>;
  /** Usage snapshots for the given accounts. */
  listUsage(accountIds: string[]): ProviderUsageSnapshot[];
  now?: () => number;
  cacheMs?: number;
}

/** The account provider type behind a workflow provider key (`acp:<id>`, or `<chat provider>:<backend>` / `jait:<backend>`). */
export function providerTypeOfKey(key: string): string | null {
  if (key.startsWith("acp:")) return key.slice(4) || null;
  const backend = key.split(":")[1];
  return backend && backend !== "default" ? backend : null;
}

export function isSnapshotExhausted(snapshot: ProviderUsageSnapshot, now: number): boolean {
  const exhausted = snapshot.status === "rejected" || (snapshot.utilization !== null && snapshot.utilization >= 1);
  if (!exhausted) return false;
  if (!snapshot.resetsAt) return true;
  const resetsAt = Date.parse(snapshot.resetsAt);
  return Number.isNaN(resetsAt) || resetsAt > now;
}

export function createProviderQuotaCheck(sources: QuotaSources): (userId: string, providerKey: string) => boolean {
  const cache = new Map<string, { at: number; available: boolean }>();
  const now = sources.now ?? Date.now;
  const cacheMs = sources.cacheMs ?? 30_000;
  return (userId, providerKey) => {
    const providerType = providerTypeOfKey(providerKey);
    if (!providerType) return true;
    const cacheKey = `${userId}\0${providerType}`;
    const at = now();
    const cached = cache.get(cacheKey);
    if (cached && at - cached.at < cacheMs) return cached.available;
    const accounts = sources.listAccounts(userId).filter((account) => account.providerType === providerType);
    let available = true;
    if (accounts.length > 0) {
      const usage = sources.listUsage(accounts.map((account) => account.id));
      available = accounts.some((account) =>
        !usage.some((snapshot) => snapshot.accountId === account.id && isSnapshotExhausted(snapshot, at)));
    }
    cache.set(cacheKey, { at, available });
    return available;
  };
}
