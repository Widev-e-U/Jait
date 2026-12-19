import { sql } from "drizzle-orm";
import type { ChatUsageCost, ChatUsageHistory, ChatUsagePeriod } from "@jait/shared";
import type { JaitDB } from "../db/connection.js";

interface UsageGroup {
  date: string;
  provider: string;
  model: string;
  currency: string | null;
  amount: number;
  reported: number;
  estimated: number;
  replies: number;
}

interface UsageFilters {
  provider?: string;
  model?: string;
  /** Inclusive ISO timestamp at which a custom range starts. */
  start?: string;
  /** Include the owner's complete saved history instead of a preset window. */
  all?: boolean;
}

const DAY_MS = 86_400_000;

function rangeBuckets(start: Date, end: Date, monthly: boolean): ChatUsageHistory["buckets"] {
  const buckets: ChatUsageHistory["buckets"] = [];
  if (!Number.isFinite(start.getTime()) || !Number.isFinite(end.getTime()) || start > end) return buckets;
  const cursor = new Date(start);
  if (monthly) {
    cursor.setUTCDate(1);
    cursor.setUTCHours(0, 0, 0, 0);
  } else {
    cursor.setUTCHours(0, 0, 0, 0);
  }
  while (cursor <= end) {
    buckets.push({ date: cursor.toISOString().slice(0, 10), reportedTokens: 0, estimatedTokens: 0 });
    if (monthly) cursor.setUTCMonth(cursor.getUTCMonth() + 1);
    else cursor.setUTCDate(cursor.getUTCDate() + 1);
  }
  return buckets;
}

function firstUsageDate(db: JaitDB, userId: string): Date | null {
  const row = db.get<{ created_at: string | null }>(sql`
    SELECT u.created_at AS created_at
    FROM sessions s JOIN chat_usage u ON u.session_id = s.id
    WHERE s.user_id = ${userId}
    ORDER BY u.created_at ASC LIMIT 1`);
  if (!row?.created_at) return null;
  const date = new Date(row.created_at);
  return Number.isFinite(date.getTime()) ? date : null;
}

export function getChatUsageHistory(
  db: JaitDB, userId: string, period: ChatUsagePeriod, now = new Date(),
  filters: UsageFilters = {},
): ChatUsageHistory {
  const customRange = Boolean(filters.start || filters.all);
  let monthly = period === "year";
  let start: Date;

  if (filters.all) {
    // Long histories stay readable as monthly buckets, including all-time
    // requests that do not specify a period explicitly.
    monthly = true;
    start = firstUsageDate(db, userId) ?? now;
  } else if (filters.start) {
    const parsed = new Date(filters.start);
    start = Number.isFinite(parsed.getTime()) ? parsed : now;
    if (now.getTime() - start.getTime() > 90 * DAY_MS) monthly = true;
  } else {
    start = new Date(now);
  }

  let buckets: ChatUsageHistory["buckets"];
  if (customRange) {
    buckets = rangeBuckets(start, now, monthly);
  } else {
    const length = { week: 7, month: 30, quarter: 90, year: 12 }[period];
    buckets = Array.from({ length }, (_, index) => {
      const date = new Date(now);
      if (monthly) {
        date.setUTCDate(1);
        date.setUTCMonth(date.getUTCMonth() - 11 + index);
      } else {
        date.setUTCDate(date.getUTCDate() - length + 1 + index);
      }
      return { date: date.toISOString().slice(0, 10), reportedTokens: 0, estimatedTokens: 0 };
    });
    start = new Date(`${buckets[0]!.date}T00:00:00.000Z`);
  }

  const byDate = new Map(buckets.map(bucket => [bucket.date, bucket]));
  const costs = new Map<string, ChatUsageCost>();
  const providers = new Set<string>();
  const models = new Set<string>();
  let trackedReplies = 0;

  // Join against current session ownership even when the counters predate a transfer.
  const rows = db.all<UsageGroup>(sql`
    SELECT substr(u.created_at, 1, ${monthly ? 7 : 10}) AS date, u.provider, u.model, u.currency,
      total(u.amount) AS amount, total(u.reported) AS reported, total(u.estimated) AS estimated, count(*) AS replies
    FROM sessions s JOIN chat_usage u ON u.session_id = s.id
    WHERE s.user_id = ${userId} AND u.created_at BETWEEN ${start.toISOString()} AND ${now.toISOString()}
    GROUP BY 1, u.provider, u.model, u.currency`);
  for (const row of rows) {
    const bucket = byDate.get(monthly ? `${row.date}-01` : row.date);
    if (!bucket) continue;
    providers.add(row.provider);
    if (filters.provider && row.provider !== filters.provider) continue;
    models.add(row.model);
    if (filters.model && row.model !== filters.model) continue;
    trackedReplies += row.replies;
    bucket.reportedTokens += row.reported;
    bucket.estimatedTokens += row.estimated;
    if (row.currency) {
      const cost = costs.get(row.currency) ?? { currency: row.currency, amount: 0, replies: 0 };
      cost.amount += row.amount;
      cost.replies += row.replies;
      costs.set(row.currency, cost);
    }
  }
  const state = db.get<{ refreshed_at: string | null }>(sql`SELECT refreshed_at FROM chat_usage_refresh WHERE id = 1`);
  return {
    buckets, trackedReplies, costs: [...costs.values()], providers: [...providers].sort(), models: [...models].sort(),
    refreshedAt: state.refreshed_at,
  };
}
