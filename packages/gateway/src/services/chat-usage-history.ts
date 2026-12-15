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

export function getChatUsageHistory(
  db: JaitDB, userId: string, period: ChatUsagePeriod, now = new Date(),
  filters: { provider?: string; model?: string } = {},
): ChatUsageHistory {
  const monthly = period === "year";
  const length = { week: 7, month: 30, quarter: 90, year: 12 }[period];
  const buckets: ChatUsageHistory["buckets"] = Array.from({ length }, (_, index) => {
    const date = new Date(now);
    if (monthly) {
      date.setUTCDate(1);
      date.setUTCMonth(date.getUTCMonth() - 11 + index);
    } else {
      date.setUTCDate(date.getUTCDate() - length + 1 + index);
    }
    return { date: date.toISOString().slice(0, 10), reportedTokens: 0, estimatedTokens: 0 };
  });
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
    WHERE s.user_id = ${userId} AND u.created_at BETWEEN ${`${buckets[0]!.date}T00:00:00.000Z`} AND ${now.toISOString()}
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
