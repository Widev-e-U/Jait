import { refreshChatUsage, startChatUsageRefresh } from "./chat-usage-refresh.js";
import { expect, it, vi } from "vitest";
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
    add("invalid-count", "2025-12-08", { rounds: [{ metrics: { promptTokens: { toString: 1 }, completionTokens: 2 } }] });
    add("malformed", "2025-12-08", "{");
    const now = new Date("2025-12-08T11:00:00Z");
    await refreshChatUsage(sqlite);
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

it("resumes the import and applies incremental changes and filters without double counting", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    sqlite.exec(`INSERT INTO sessions (id, user_id, created_at, last_active_at)
      VALUES ('mine', 'u1', '2025-01-01', '2025-12-01')`);
    const add = sqlite.prepare(`INSERT INTO messages (id, session_id, role, content, created_at, context_flow)
      VALUES (?, 'mine', 'assistant', '', ?, ?)`);
    const flow = (provider: string, model: string) => JSON.stringify({
      provider, model, usageSummary: { totalTokens: 10, cost: { amount: 1, currency: "EUR", basis: "configured-rates" } },
    });
    const now = new Date("2025-12-08T23:59:59.999Z");
    const week = () => getChatUsageHistory(db, "u1", "week", now);
    for (let i = 0; i < 40; i++) add.run(String(i), now.toISOString(), flow("A", "small"));
    sqlite.exec("DELETE FROM chat_usage_pending"); // Existing messages predate the migration.
    const controller = new AbortController();
    const partial = refreshChatUsage(sqlite, controller.signal);
    controller.abort();
    await partial;
    expect(week().refreshedAt).toBeNull();
    await refreshChatUsage(sqlite);
    expect(week().trackedReplies).toBe(40);
    expect(week().refreshedAt).toBeTruthy();
    add.run("extra", "2025-12-02T00:00:00.000Z", flow("B", "large"));
    add.run("older", "2025-12-01T23:59:59.999Z", flow("C", "older"));
    add.run("latest", now.toISOString(), flow("A", "medium"));
    expect(week().trackedReplies).toBe(40);
    await refreshChatUsage(sqlite);
    await refreshChatUsage(sqlite);
    expect(week().trackedReplies).toBe(42);
    const result = getChatUsageHistory(db, "u1", "week", now, { provider: "A", model: "medium" });
    expect(result.buckets).toHaveLength(7);
    expect(result.buckets.at(-1)?.reportedTokens).toBe(10);
    expect(result.providers).toEqual(["A", "B"]);
    expect(result.models).toEqual(["medium", "small"]);
    expect(result.costs).toEqual([{ amount: 1, currency: "EUR", replies: 1 }]);
    expect(getChatUsageHistory(db, "u1", "quarter", now).buckets).toHaveLength(90);
    expect(getChatUsageHistory(db, "u1", "quarter", now).trackedReplies).toBe(43);
    sqlite.prepare("UPDATE messages SET context_flow = ? WHERE id = 'extra'").run(flow("A", "small"));
    sqlite.exec("DELETE FROM messages WHERE id = 'latest'");
    await refreshChatUsage(sqlite);
    expect(week().trackedReplies).toBe(41);
    expect(week().providers).toEqual(["A"]);
    expect(week().models).toEqual(["small"]);
    sqlite.exec("UPDATE sessions SET user_id = 'u2' WHERE id = 'mine'");
    expect(week().providers).toEqual([]);
    expect(getChatUsageHistory(db, "u2", "week", now).trackedReplies).toBe(41);
  } finally {
    sqlite.close();
  }
});

it("runs on startup and every 15 minutes until shutdown", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  let stop: (() => Promise<void>) | undefined;
  try {
    migrateDatabase(sqlite);
    sqlite.exec(`INSERT INTO sessions (id, user_id, created_at, last_active_at)
      VALUES ('mine', 'u1', '2025-01-01', '2025-12-01')`);
    const history = () => getChatUsageHistory(db, "u1", "week", new Date("2025-12-08T23:59:59Z"));
    const onError = vi.fn();
    stop = startChatUsageRefresh(sqlite, onError);
    expect(history().refreshedAt).toBeTruthy();
    sqlite.exec(`INSERT INTO messages (id, session_id, role, content, created_at, context_flow)
      VALUES ('one', 'mine', 'assistant', '', '2025-12-08T10:00:00.000Z', '{"usageSummary":{"totalTokens":10}}')`);
    await vi.advanceTimersByTimeAsync(899_999);
    expect(history().trackedReplies).toBe(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(history().trackedReplies).toBe(1);
    await stop();
    stop = undefined;
    sqlite.exec("UPDATE messages SET context_flow = context_flow WHERE id = 'one'");
    await vi.advanceTimersByTimeAsync(900_000);
    expect(history().trackedReplies).toBe(0);
    expect(onError).not.toHaveBeenCalled();
  } finally {
    await stop?.();
    vi.useRealTimers();
    sqlite.close();
  }
});

it("ignores malformed dates in the current usage window", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    sqlite.exec(`INSERT INTO sessions (id, user_id, created_at, last_active_at)
      VALUES ('bad-date', 'owner', '2025-01-01', '2025-01-01')`);
    const yesterday = new Date(Date.now() - 86_400_000).toISOString().slice(0, 10);
    sqlite.prepare(`INSERT INTO chat_usage (message_id, session_id, created_at, provider, model, reported, estimated)
      VALUES ('invalid', 'bad-date', ?, 'test', 'model', 100, 0)`).run(yesterday);
    expect(getChatUsageHistory(db, "owner", "week").trackedReplies).toBe(1);
    // Lexically between Feb 28 and Mar 1, but not a real calendar date.
    sqlite.exec("UPDATE chat_usage SET created_at='2025-02-30T00:00:00.000Z'");
    expect(getChatUsageHistory(db, "owner", "week", new Date("2025-03-01T12:00:00Z")).trackedReplies).toBe(0);
  } finally { sqlite.close(); }
});

it("applies exact custom datetime bounds and reads all-time history", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    sqlite.exec(`INSERT INTO sessions (id, user_id, created_at, last_active_at)
      VALUES ('mine', 'u1', '2024-01-01', '2025-12-08')`);
    const add = sqlite.prepare(`INSERT INTO chat_usage
      (message_id, session_id, created_at, provider, model, reported, estimated)
      VALUES (?, 'mine', ?, 'test', 'model', ?, 0)`);
    add.run("older", "2024-01-15T10:00:00.000Z", 32);
    add.run("before", "2025-11-30T23:59:59.999Z", 100);
    add.run("before-start", "2025-12-01T11:59:59.999Z", 200);
    add.run("at-start", "2025-12-01T12:00:00.000Z", 4);
    add.run("at-end", "2025-12-08T12:00:00.000Z", 8);
    add.run("after-end", "2025-12-08T12:00:00.001Z", 16);
    const now = new Date("2025-12-08T12:00:00.000Z");

    const custom = getChatUsageHistory(db, "u1", "month", now, { start: "2025-12-01T12:00:00.000Z" });
    expect(custom.buckets).toHaveLength(8);
    expect(custom.buckets[0]).toEqual({ date: "2025-12-01", reportedTokens: 4, estimatedTokens: 0 });
    expect(custom.buckets.at(-1)).toEqual({ date: "2025-12-08", reportedTokens: 8, estimatedTokens: 0 });
    expect(custom.trackedReplies).toBe(2);

    const all = getChatUsageHistory(db, "u1", "year", new Date("2025-12-08T12:00:00.001Z"), { all: true });
    expect(all.buckets).toHaveLength(24);
    expect(all.buckets[0]?.date).toBe("2024-01-01");
    expect(all.buckets.at(-1)?.date).toBe("2025-12-01");
    expect(all.trackedReplies).toBe(6);
    expect(all.buckets.reduce((sum, bucket) => sum + bucket.reportedTokens, 0)).toBe(360);
  } finally { sqlite.close(); }
});

it("handles an empty history and custom ranges outside the current month", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    const now = new Date("2025-05-01T10:00:00Z");
    const history = (filters: { all?: boolean; start?: string }) =>
      getChatUsageHistory(db, "owner", "week", now, filters).buckets.map(bucket => bucket.date);
    expect(history({ all: true })).toEqual(["2025-05-01"]);
    expect(history({ start: "2026-01-01" })).toEqual([]);
    expect(history({ start: "2025-01-10" })).toEqual(["2025-01-01", "2025-02-01", "2025-03-01", "2025-04-01", "2025-05-01"]);
  } finally {
    sqlite.close();
  }
});
