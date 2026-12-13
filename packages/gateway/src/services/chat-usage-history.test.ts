import { expect, it } from "vitest";
import { migrateDatabase, openDatabase } from "../db/connection.js";
import { getChatUsageHistory } from "./chat-usage-history.js";

it("uses saved usage once per reply, reads legacy rounds, and scopes both periods to the owner", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    sqlite.exec(`INSERT INTO sessions (id, user_id, created_at, last_active_at)
      VALUES ('mine', 'u1', '2025-01-01', '2025-12-01'), ('other', 'u2', '2025-01-01', '2025-12-01')`);
    const insert = sqlite.prepare(`INSERT INTO messages (id, session_id, role, content, created_at, context_flow)
      VALUES (?, ?, ?, '', ?, ?)`);
    const add = (id: string, date: string, flow: unknown, session = "mine", role = "assistant") => {
      insert.run(id, session, role, `${date}T10:00:00.000Z`, typeof flow === "string" ? flow : JSON.stringify(flow));
    };
    const cost = { amount: 0.02, currency: "USD", basis: "configured-rates" };
    add("summary", "2025-12-08", { usageSummary: { totalTokens: 200, cost }, rounds: [{ metrics: { totalTokens: 100, cost } }] });
    add("legacy", "2025-12-08", { rounds: [
      { metrics: { promptTokens: "0x0b", completionTokens: [7], tokenUsageEstimated: "false" } },
      { metrics: { promptTokens: true, completionTokens: "0b100", tokenUsageEstimated: "" } },
      { metrics: { totalTokens: 2, tokenUsageEstimated: [] } },
      { metrics: { promptTokens: [true], completionTokens: 900 } },
      { metrics: { totalTokens: "999", promptTokens: 400, completionTokens: 500 } },
      { metrics: { totalTokens: 9_007_199_254_740_992 } },
      {},
    ] });
    add("first-day", "2025-11-09", { rounds: [{ metrics: { totalTokens: 12 } }] });
    add("first-month", "2025-01-01", { usageSummary: { totalTokens: 20 } });
    add("too-old", "2024-12-30", { usageSummary: { totalTokens: 999 } });
    add("future", "2025-12-09", { usageSummary: { totalTokens: 999 } });
    add("other-user", "2025-12-08", { usageSummary: { totalTokens: 999 } }, "other");
    add("not-assistant", "2025-12-08", { usageSummary: { totalTokens: 999 } }, "mine", "user");
    add("zero", "2025-12-08", { rounds: [{ metrics: { totalTokens: 0 } }] });
    add("malformed", "2025-12-08", "{");
    const now = new Date("2025-12-08T11:00:00Z");
    const month = getChatUsageHistory(db, "u1", "month", now);
    expect(month.buckets).toHaveLength(30);
    expect(month.buckets[0]).toEqual({ date: "2025-11-09", reportedTokens: 12, estimatedTokens: 0 });
    expect(month.buckets.at(-1)).toEqual({ date: "2025-12-08", reportedTokens: 205, estimatedTokens: 20 });
    expect(month.trackedReplies).toBe(3);
    expect(month.costs).toEqual([{ amount: 0.02, currency: "USD", replies: 1 }]);
    const year = getChatUsageHistory(db, "u1", "year", now);
    expect(year.buckets).toHaveLength(12);
    expect(year.buckets[0]).toEqual({ date: "2025-01-01", reportedTokens: 20, estimatedTokens: 0 });
    expect(year.buckets.at(-1)).toEqual({ date: "2025-12-01", reportedTokens: 205, estimatedTokens: 20 });
    expect(year.trackedReplies).toBe(4);
  } finally {
    sqlite.close();
  }
});
