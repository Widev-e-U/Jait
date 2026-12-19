import type { OpenCodeGoUsage } from "./subscription-usage-fetchers.js";
/**
 * Provider usage — subscription rate-limit tracking.
 *
 * Claude Code's ACP wrapper (@agentclientprotocol/claude-agent-acp) forwards
 * real subscription quota data (five-hour session limit, seven-day weekly
 * limit, etc.) inside `usage_update` events at
 * `update._meta["_claude/rateLimit"]`, typed as the Claude Agent SDK's
 * `SDKRateLimitInfo`. This service persists the latest snapshot per
 * (account, rate-limit type) and fires a one-time warning notification when
 * utilization crosses a threshold, so it doesn't re-notify on every event.
 *
 * Codex snapshots are read on demand through its app server, and Ollama Cloud
 * snapshots are read from its authenticated usage endpoint.
 */

import { and, eq, notInArray } from "drizzle-orm";
import type { JaitDB } from "../db/connection.js";
import { providerUsage } from "../db/schema.js";
import type { NotificationService } from "./notifications.js";
import type {
  AntigravityUsageResponse,
  CodexRateLimitResetCredits,
  CodexRateLimitsResponse,
  MuseUsageResponse,
  OllamaUsageResponse,
} from "./provider-quota-fetchers.js";
import { isOllamaQuotaUsageResponse } from "./provider-quota-fetchers.js";
import { deriveOllamaResetWindow, parseOllamaResetSource, type OllamaResetSource } from "./provider-reset-windows.js";

/** Mirrors the Claude Agent SDK's `SDKRateLimitInfo` (see @anthropic-ai/claude-agent-sdk). */
export interface ClaudeRateLimitInfo {
  status: "allowed" | "allowed_warning" | "rejected";
  resetsAt?: number;
  rateLimitType?: "five_hour" | "seven_day" | "seven_day_opus" | "seven_day_sonnet" | "seven_day_overage_included" | "overage";
  utilization?: number;
  isUsingOverage?: boolean;
  [key: string]: unknown;
}

export interface ProviderUsageSnapshot {
  accountId: string;
  rateLimitType: string;
  providerType: string;
  status: string | null;
  utilization: number | null;
  resetsAt: string | null;
  isUsingOverage: boolean;
  updatedAt: string;
  planType: string | null;
  windowDurationMins: number | null;
  /**
   * How `resetsAt` was determined. Ollama's usage endpoint does not publish reset
   * times, so those snapshots report whether the value was observed, carried
   * forward, or estimated — null for providers that report resets directly.
   */
  resetSource: OllamaResetSource | null;
  credits: {
    hasCredits?: boolean;
    unlimited?: boolean;
    balance?: string | null;
  } | null;
  /** Unused "reset usage" credits (Codex's periodically granted reset buttons). */
  resetCredits: CodexRateLimitResetCredits | null;
  models: Array<{ name: string; requestCount: number }>;
  activityCost: string | null;
  requestCount?: number | null;
  quotaRefreshMissing?: boolean;
  usagePeriod?: { from: string; until: string; range: string } | null;
  /** Signed-in provider account behind this snapshot (e.g. an Ollama Cloud email). */
  accountLabel: string | null;
  /** Optional human-readable label for provider-specific buckets (e.g. Antigravity). */
  label?: string | null;
  /** Optional model-group heading for grouped provider quotas (e.g. "Gemini Models"). */
  groupName?: string | null;
  /** Optional model-group description (e.g. models sharing this quota group). */
  groupDescription?: string | null;
}

const WARNING_THRESHOLD = 0.9;

function labelForRateLimitType(type: string): string {
  switch (type) {
    case "five_hour":
      return "session limit";
    case "seven_day":
      return "weekly limit";
    case "seven_day_opus":
      return "Opus weekly limit";
    case "seven_day_sonnet":
      return "Sonnet weekly limit";
    case "overage":
      return "extra usage";
    default:
      return type;
  }
}

export class ProviderUsageService {
  constructor(private readonly db: JaitDB) {}

  private notifications: NotificationService | undefined;
  /** Tracks which (accountId, rateLimitType) pairs already crossed the warning threshold, to avoid re-notifying on every event until it resets. */
  private readonly warned = new Set<string>();

  attachNotifications(notifications: NotificationService): void {
    this.notifications = notifications;
  }


  recordClaudeRateLimit(accountId: string, providerType: string, info: ClaudeRateLimitInfo): void {
    // Claude reports every window's utilization in unifiedWindows; the top-level
    // fields only describe the representative window and often lack utilization.
    const windows = info.unifiedWindows;
    if (windows && typeof windows === "object" && !Array.isArray(windows)) {
      const { unifiedWindows: _windows, ...rest } = info;
      for (const [type, window] of Object.entries(windows as Record<string, { utilization?: unknown; resetsAt?: unknown }>)) {
        if (!window || typeof window !== "object") continue;
        const representative = type === info.rateLimitType;
        this.recordClaudeWindow(accountId, providerType, {
          ...rest,
          status: representative ? info.status : (typeof window.utilization === "number" && window.utilization >= 1 ? "rejected" : "allowed"),
          rateLimitType: type as ClaudeRateLimitInfo["rateLimitType"],
          utilization: typeof window.utilization === "number" ? window.utilization : undefined,
          resetsAt: typeof window.resetsAt === "number" ? window.resetsAt : undefined,
        });
      }
      if (info.rateLimitType && info.rateLimitType in windows) return;
    }
    this.recordClaudeWindow(accountId, providerType, info);
  }

  private recordClaudeWindow(accountId: string, providerType: string, info: ClaudeRateLimitInfo): void {
    const rateLimitType = info.rateLimitType ?? "unknown";
    const updatedAt = new Date().toISOString();
    const resetsAt = typeof info.resetsAt === "number" ? new Date(info.resetsAt * 1000).toISOString() : null;
    const utilization = typeof info.utilization === "number" ? info.utilization : null;

    const existing = this.db
      .select()
      .from(providerUsage)
      .where(and(eq(providerUsage.accountId, accountId), eq(providerUsage.rateLimitType, rateLimitType)))
      .get();

    const row = {
      accountId,
      rateLimitType,
      providerType,
      status: info.status,
      utilization,
      resetsAt,
      isUsingOverage: info.isUsingOverage ? 1 : 0,
      rawJson: JSON.stringify(info),
      updatedAt,
    };
    if (existing) {
      this.db
        .update(providerUsage)
        .set(row)
        .where(and(eq(providerUsage.accountId, accountId), eq(providerUsage.rateLimitType, rateLimitType)))
        .run();
    } else {
      this.db.insert(providerUsage).values(row).run();
    }

    const warnKey = `${accountId}:${rateLimitType}`;
    const isNearLimit = info.status === "allowed_warning" || info.status === "rejected" || (utilization !== null && utilization >= WARNING_THRESHOLD);
    if (isNearLimit && !this.warned.has(warnKey)) {
      this.warned.add(warnKey);
      const label = labelForRateLimitType(rateLimitType);
      const detail = utilization !== null ? `at ${Math.round(utilization * 100)}%` : "near its limit";
      this.notifications?.warning("Approaching usage limit", `Claude Code's ${label} is ${detail}.`, "/settings?tab=usage");
    } else if (!isNearLimit && this.warned.has(warnKey)) {
      this.warned.delete(warnKey);
    }
  }

  recordCodexRateLimits(accountId: string, response: CodexRateLimitsResponse): void {
    const { rateLimits } = response;
    // A team/workspace account can be blocked while its window percentages are
    // still below 100 (for example when workspace credits run out), so the
    // account-level flag is authoritative for "full". hasCredits only describes
    // extra usage credits; having none does not exhaust included subscription usage.
    const accountExhausted = response.ordinaryUsageAllowed === false ||
      rateLimits.spendControlReached === true ||
      rateLimits.rateLimitReachedType === "workspace_member_credits_depleted";
    const windows = [
      ["primary", rateLimits.primary],
      ["secondary", rateLimits.secondary],
    ] as const;
    // A successful Codex read describes the complete set of subscription windows.
    // Replace it as a unit so a removed window cannot survive a plan change.
    this.db.transaction((tx) => {
      const activeTypes: string[] = [];
      for (const [fallbackType, window] of windows) {
        if (!window) continue;
        const rateLimitType = window.windowDurationMins === 300 ? "five_hour" : window.windowDurationMins === 10_080 ? "seven_day" : fallbackType;
        const utilization = Math.min(1, Math.max(0, window.usedPercent / 100));
        activeTypes.push(rateLimitType);
        this.recordSnapshot({
          accountId,
          rateLimitType,
          providerType: "codex",
          status: utilization >= 1 || accountExhausted ? "rejected" : utilization >= WARNING_THRESHOLD ? "allowed_warning" : "allowed",
          utilization,
          // Codex reports epoch seconds (verified against codex-cli 0.163).
          resetsAt: typeof window.resetsAt === "number" ? new Date(window.resetsAt * 1000).toISOString() : null,
          isUsingOverage: false,
          raw: {
            planType: rateLimits.planType ?? null,
            ordinaryUsageAllowed: response.ordinaryUsageAllowed ?? null,
            windowDurationMins: window.windowDurationMins,
            resetSource: typeof window.resetsAt === "number" ? "provider-reported" : null,
            credits: rateLimits.credits ?? null,
            resetCredits: response.rateLimitResetCredits ?? null,
            rateLimitReachedType: rateLimits.rateLimitReachedType ?? null,
            spendControlReached: rateLimits.spendControlReached ?? null,
          },
        }, tx);
      }
      tx.delete(providerUsage).where(and(
        eq(providerUsage.accountId, accountId),
        eq(providerUsage.providerType, "codex"),
        activeTypes.length ? notInArray(providerUsage.rateLimitType, activeTypes) : undefined,
      )).run();
    });
  }

  recordOllamaUsage(
    accountId: string,
    response: OllamaUsageResponse,
    planType?: string | null,
    accountLabel?: string | null,
  ): void {
    if (!isOllamaQuotaUsageResponse(response) && "totals" in response) {
      // Activity is not a quota refresh: retain the last provider-reported limits.
      this.recordSnapshot({
        accountId, rateLimitType: "request_activity", providerType: "ollama",
        status: null, utilization: null, resetsAt: null, isUsingOverage: false,
        raw: {
          planType: planType ?? null, accountLabel: accountLabel ?? null,
          requestCount: response.totals.request_count,
          usagePeriod: { from: response.from, until: response.until, range: response.range },
        },
      });
      return;
    }
    if (!isOllamaQuotaUsageResponse(response)) return;
    this.db.delete(providerUsage).where(and(eq(providerUsage.accountId, accountId), eq(providerUsage.rateLimitType, "request_activity"))).run();
    if (response.source === "balance") {
      for (const [type, limit] of [["five_hour", response.limits.session], ["seven_day", response.limits.weekly], ["monthly", response.limits.monthly]] as const) {
        if (!limit) this.db.delete(providerUsage).where(and(eq(providerUsage.accountId, accountId), eq(providerUsage.rateLimitType, type))).run();
      }
    }
    const buckets = [
      ["five_hour", response.limits.session, 300],
      ["seven_day", response.limits.weekly, 10_080],
      ["monthly", response.limits.monthly, 43_200],
    ] as const;
    const now = new Date();
    for (const [rateLimitType, limit, windowDurationMins] of buckets) {
      if (!limit) continue;
      const utilization = Math.min(1, Math.max(0, limit.usage));
      const existing = this.db
        .select()
        .from(providerUsage)
        .where(and(eq(providerUsage.accountId, accountId), eq(providerUsage.rateLimitType, rateLimitType)))
        .get();
      let previousRaw: Record<string, unknown> = {};
      if (existing) {
        try {
          previousRaw = JSON.parse(existing.rawJson) as Record<string, unknown>;
        } catch {
          /* old snapshot */
        }
      }
      // The endpoint reports usage but no reset time, so the window is
      // reconstructed (and refined by observed rollovers) rather than echoed.
      const resetWindow = deriveOllamaResetWindow({
        windowDurationMins,
        now,
        utilization,
        previous: existing
          ? {
              utilization: existing.utilization ?? null,
              resetsAt: existing.resetsAt ?? null,
              source: parseOllamaResetSource(previousRaw.resetSource),
              observedAt: existing.updatedAt ?? null,
            }
          : null,
        anchorIso: response.activity?.period?.starting_at ?? null,
      });
      this.recordSnapshot({
        accountId,
        rateLimitType,
        providerType: "ollama",
        status: utilization >= 1 ? "rejected" : utilization >= WARNING_THRESHOLD ? "allowed_warning" : "allowed",
        utilization,
        resetsAt: (response.source === "settings" || response.source === "balance") ? limit.resetsAt ?? null : resetWindow.resetsAt,
        isUsingOverage: false,
        raw: {
          planType: planType ?? null,
          windowDurationMins,
          accountLabel: accountLabel ?? null,
          windowStartAt: resetWindow.windowStartAt,
          resetSource: (response.source === "settings" || response.source === "balance") ? (limit.resetsAt ? "provider-reported" : null) : resetWindow.source,
          models: limit.models.map((model) => ({
            name: model.name,
            requestCount: model.request_count,
          })),
          activityCost: response.source === "balance" && rateLimitType === "monthly" && response.includedBalance != null && response.includedAllowance != null
            ? `$${(response.includedAllowance - response.includedBalance).toFixed(2)} of $${response.includedAllowance.toFixed(2)} included` : response.activity?.cost ?? null,
          credits: response.source === "balance" && rateLimitType === "monthly" && response.purchasedBalance != null ? { balance: response.purchasedBalance.toFixed(2) } : null,
        },
      });
    }
  }

  recordOpenCodeGoUsage(accountId: string, response: OpenCodeGoUsage): void {
    for (const [name, rateLimitType, windowDurationMins] of [
      ["rolling", "five_hour", 300], ["weekly", "seven_day", 10_080], ["monthly", "monthly", null],
    ] as const) {
      const window = response.usage[name];
      this.recordSnapshot({ accountId, rateLimitType, providerType: "opencode-go",
        status: window.status === "rate-limited" ? "rejected" : window.percent >= 90 ? "allowed_warning" : "allowed",
        utilization: window.percent / 100, resetsAt: window.resetsAt, isUsingOverage: false,
        raw: {
          planType: "Go",
          windowDurationMins,
          resetSource: window.resetsAt ? "provider-reported" : null,
        },
      });
    }
  }

  recordAntigravityUsage(accountId: string, response: AntigravityUsageResponse): void {
    const activeTypes = new Set<string>();
    for (const group of response.groups) {
      for (const bucket of group.buckets) {
        activeTypes.add(bucket.id);
        const utilization = Math.min(1, Math.max(0, 1 - bucket.remainingFraction));
        const windowDurationMins = bucket.window === "5h" ? 300 : bucket.window === "weekly" ? 10_080 : null;
        const label = bucket.window === "5h"
          ? "5-hour limit"
          : bucket.window === "weekly"
            ? "Weekly limit"
            : bucket.name;
        this.recordSnapshot({
          accountId,
          rateLimitType: bucket.id,
          providerType: "antigravity-acp",
          status: utilization >= 1 ? "rejected" : utilization >= WARNING_THRESHOLD ? "allowed_warning" : "allowed",
          utilization,
          resetsAt: bucket.resetsAt,
          isUsingOverage: false,
          raw: {
            windowDurationMins,
            resetSource: bucket.resetsAt ? "provider-reported" : null,
            label,
            groupName: group.name,
            groupDescription: group.description,
          },
        });
      }
    }
    const existingRows = this.db
      .select()
      .from(providerUsage)
      .where(eq(providerUsage.accountId, accountId))
      .all();
    for (const row of existingRows) {
      if (!activeTypes.has(row.rateLimitType)) {
        this.db
          .delete(providerUsage)
          .where(and(eq(providerUsage.accountId, accountId), eq(providerUsage.rateLimitType, row.rateLimitType)))
          .run();
      }
    }
  }

  recordVibeUsage(accountId: string, allowance: {
    usedPercent: number;
    resetsAt: string | null;
    paygEnabled: boolean;
    planType: string | null;
  }): void {
    const utilization = Math.min(1, allowance.usedPercent / 100);
    this.recordSnapshot({
      accountId,
      rateLimitType: "monthly",
      providerType: "mistral-vibe",
      status: utilization >= 1 && !allowance.paygEnabled ? "rejected" : utilization >= WARNING_THRESHOLD ? "allowed_warning" : "allowed",
      utilization,
      resetsAt: allowance.resetsAt,
      isUsingOverage: allowance.paygEnabled && allowance.usedPercent > 100,
      raw: { planType: allowance.planType },
    });
  }

  recordMuseUsage(accountId: string, response: MuseUsageResponse): void {
    // A successful read describes the complete allowance as one set, so
    // replace it as a unit (a window Muse stops reporting must not survive).
    const windows = [
      ["window", response.window, "Session window", null],
      ["seven_day", response.weekly, "Weekly limit", 10_080],
    ] as const;
    const activeTypes: string[] = [];
    for (const [rateLimitType, window, label, windowDurationMins] of windows) {
      if (!window) continue;
      activeTypes.push(rateLimitType);
      const utilization = Math.min(1, Math.max(0, window.usedPercent / 100));
      this.recordSnapshot({
        accountId,
        rateLimitType,
        providerType: "muse-code",
        status: utilization >= 1 ? "rejected" : utilization >= WARNING_THRESHOLD ? "allowed_warning" : "allowed",
        utilization,
        resetsAt: window.resetsAtMs != null ? new Date(window.resetsAtMs).toISOString() : null,
        isUsingOverage: false,
        raw: {
          planType: response.tier,
          windowDurationMins,
          resetSource: window.resetsAtMs != null ? "provider-reported" : null,
          label,
        },
      });
    }
    if (activeTypes.length > 0) {
      this.db.delete(providerUsage).where(and(
        eq(providerUsage.accountId, accountId),
        eq(providerUsage.providerType, "muse-code"),
        notInArray(providerUsage.rateLimitType, activeTypes),
      )).run();
    }
  }

  private recordSnapshot(input: {
    accountId: string;
    rateLimitType: string;
    providerType: string;
    status: string | null;
    utilization: number | null;
    resetsAt: string | null;
    isUsingOverage: boolean;
    raw: Record<string, unknown>;
  }, db = this.db): void {
    const updatedAt = new Date().toISOString();
    const existing = db
      .select()
      .from(providerUsage)
      .where(and(eq(providerUsage.accountId, input.accountId), eq(providerUsage.rateLimitType, input.rateLimitType)))
      .get();
    const row = {
      accountId: input.accountId,
      rateLimitType: input.rateLimitType,
      providerType: input.providerType,
      status: input.status,
      utilization: input.utilization,
      resetsAt: input.resetsAt,
      isUsingOverage: input.isUsingOverage ? 1 : 0,
      rawJson: JSON.stringify(input.raw),
      updatedAt,
    };
    if (existing) {
      db
        .update(providerUsage)
        .set(row)
        .where(and(eq(providerUsage.accountId, input.accountId), eq(providerUsage.rateLimitType, input.rateLimitType)))
        .run();
    } else {
      db.insert(providerUsage).values(row).run();
    }
  }

  listForUser(accountIds: string[]): ProviderUsageSnapshot[] {
    if (accountIds.length === 0) return [];
    const rows = this.db.select().from(providerUsage).all().filter((row) => accountIds.includes(row.accountId));
    const activityAccounts = new Set(rows.filter(row => row.providerType === "ollama" && row.rateLimitType === "request_activity").map(row => row.accountId));
    return rows.map((row) => {
        let raw: Record<string, unknown> = {};
        try {
          raw = JSON.parse(row.rawJson) as Record<string, unknown>;
        } catch {
          /* old snapshot */
        }
        const credits = raw.credits && typeof raw.credits === "object" ? (raw.credits as ProviderUsageSnapshot["credits"]) : null;
        const models = Array.isArray(raw.models)
          ? raw.models.filter(
              (model): model is { name: string; requestCount: number } =>
                !!model &&
                typeof model === "object" &&
                typeof (model as { name?: unknown }).name === "string" &&
                typeof (model as { requestCount?: unknown }).requestCount === "number",
            )
          : [];
        return {
          accountId: row.accountId,
          rateLimitType: row.rateLimitType,
          providerType: row.providerType,
          status: row.status,
          utilization: row.utilization,
          resetsAt: row.resetsAt,
          isUsingOverage: !!row.isUsingOverage,
          updatedAt: row.updatedAt,
          planType: typeof raw.planType === "string" ? raw.planType : null,
          windowDurationMins: typeof raw.windowDurationMins === "number" ? raw.windowDurationMins : null,
          resetSource: parseOllamaResetSource(raw.resetSource),
          credits,
          resetCredits: raw.resetCredits && typeof raw.resetCredits === "object" ? raw.resetCredits as ProviderUsageSnapshot["resetCredits"] : null,
          models,
          quotaRefreshMissing: row.providerType === "ollama" && row.rateLimitType !== "request_activity" && activityAccounts.has(row.accountId),
          requestCount: typeof raw.requestCount === "number" ? raw.requestCount : null,
          usagePeriod: raw.usagePeriod && typeof raw.usagePeriod === "object" ? raw.usagePeriod as { from: string; until: string; range: string } : null,
          activityCost: typeof raw.activityCost === "string" ? raw.activityCost : null,
          accountLabel: typeof raw.accountLabel === "string" ? raw.accountLabel : null,
          ...(typeof raw.label === "string" ? { label: raw.label } : {}),
          ...(typeof raw.groupName === "string" ? { groupName: raw.groupName } : {}),
          ...(typeof raw.groupDescription === "string" ? { groupDescription: raw.groupDescription } : {}),
        };
      });
  }
}
