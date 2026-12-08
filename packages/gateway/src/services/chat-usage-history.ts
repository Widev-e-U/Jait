import { and, eq, gte, lte, sql } from "drizzle-orm";
import type { ChatUsageCost, ChatUsageHistory, ChatUsagePeriod, UsageSummary } from "@jait/shared";
import type { JaitDB } from "../db/connection.js";
import { messages, sessions } from "../db/schema.js";

function positiveTokens(metrics: Partial<UsageSummary> | null): number {
  const tokens = metrics?.totalTokens ?? (Number(metrics?.promptTokens) + Number(metrics?.completionTokens));
  return Number.isSafeInteger(tokens) && tokens > 0 ? tokens : 0;
}

export function getChatUsageHistory(db: JaitDB, userId: string, period: ChatUsagePeriod, now = new Date()): ChatUsageHistory {
  const monthly = period === "year";
  const buckets: ChatUsageHistory["buckets"] = Array.from({ length: monthly ? 12 : 30 }, (_, index) => {
    const date = new Date(now);
    if (monthly) {
      date.setUTCDate(1);
      date.setUTCMonth(date.getUTCMonth() - 11 + index);
    } else {
      date.setUTCDate(date.getUTCDate() - 29 + index);
    }
    return { date: date.toISOString().slice(0, 10), reportedTokens: 0, estimatedTokens: 0 };
  });
  const byDate = new Map(buckets.map(bucket => [bucket.date, bucket]));
  const costs = new Map<string, ChatUsageCost>();
  let trackedReplies = 0;

  // Keep the large context snapshots in SQLite. Older chats only have round metrics.
  const rows = db.select({
    date: sql<string>`substr(${messages.createdAt}, 1, ${monthly ? 7 : 10})`,
    usage: sql<string>`CASE WHEN json_valid(${messages.contextFlow}) THEN
      CASE WHEN json_extract(${messages.contextFlow}, '$.usageSummary.totalTokens') > 0
        THEN json_array(json_extract(${messages.contextFlow}, '$.usageSummary'))
        ELSE (SELECT json_group_array(json_extract(value, '$.metrics'))
          FROM json_each(${messages.contextFlow}, '$.rounds') WHERE type = 'object')
      END
    END`,
  }).from(sessions).innerJoin(messages, eq(messages.sessionId, sessions.id)).where(and(
    eq(sessions.userId, userId), eq(messages.role, "assistant"),
    gte(messages.createdAt, `${buckets[0]!.date}T00:00:00.000Z`),
    lte(messages.createdAt, now.toISOString()), sql`${messages.contextFlow} IS NOT NULL`,
  )).all();

  for (const row of rows) {
    const bucket = byDate.get(monthly ? `${row.date}-01` : row.date);
    if (!bucket || !row.usage) continue;
    const recorded = JSON.parse(row.usage) as Array<Partial<UsageSummary> | null>;
    const metrics = recorded.map(usage => ({ usage, tokens: positiveTokens(usage) }))
      .filter(entry => entry.tokens > 0);
    if (!metrics.length) continue;
    trackedReplies++;
    for (const { usage, tokens } of metrics) {
      if (usage?.tokenUsageEstimated) bucket.estimatedTokens += tokens;
      else bucket.reportedTokens += tokens;
    }

    const firstCost = metrics[0]?.usage?.cost;
    if (metrics.length !== recorded.length || !firstCost || !/^[A-Z]{3}$/.test(firstCost.currency)) continue;
    let amount = 0;
    const priced = metrics.every(({ usage }) => {
      const cost = usage?.cost;
      if (!cost || cost.basis !== "configured-rates" || cost.currency !== firstCost.currency
        || !Number.isFinite(cost.amount) || cost.amount < 0) return false;
      amount += cost.amount;
      return true;
    });
    if (priced) {
      const total = costs.get(firstCost.currency) ?? { currency: firstCost.currency, amount: 0, replies: 0 };
      total.amount += amount;
      total.replies++;
      costs.set(total.currency, total);
    }
  }

  return { buckets, trackedReplies, costs: [...costs.values()] };
}
