import { describe, expect, it } from "vitest";
import { and, desc, eq, sql } from "drizzle-orm";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { messageContextMetadata as messageContextMetadataTable, messages as messagesTable } from "../db/schema.js";
import { persistedMessageWindow } from "./chat.js";

describe("persistedMessageWindow pagination", () => {
  async function setupDb() {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    return { db, sqlite };
  }

  it("paginates backwards across tail-side and head-side windows with identical ordering and visibleIndex", async () => {
    const { db, sqlite } = await setupDb();
    try {
      const sessionId = "sess-pag-1";
      // Mix normal visible rows, tool rows, inline-terminal-receipt rows, and timestamp ties.
      const rows = [
        { id: "m-01", role: "user", content: "v0", segments: null, createdAt: "2026-01-01T00:00:00.000Z" },
        { id: "m-02", role: "tool", content: "hidden-tool", segments: null, createdAt: "2026-01-01T00:00:01.000Z" },
        { id: "m-03", role: "assistant", content: "v1", segments: null, createdAt: "2026-01-01T00:00:02.000Z" },
        // Identical createdAt tie-breaker: m-04a must precede m-04b and m-04c.
        { id: "m-04c", role: "user", content: "v4", segments: null, createdAt: "2026-01-01T00:00:03.000Z" },
        { id: "m-04a", role: "user", content: "v2", segments: null, createdAt: "2026-01-01T00:00:03.000Z" },
        { id: "m-04b", role: "assistant", content: "v3", segments: null, createdAt: "2026-01-01T00:00:03.000Z" },
        { id: "m-05", role: "system", content: "hidden-receipt", segments: '"inline-terminal-receipt"', createdAt: "2026-01-01T00:00:04.000Z" },
        { id: "m-06", role: "system", content: "v5", segments: null, createdAt: "2026-01-01T00:00:05.000Z" },
        { id: "m-07", role: "user", content: "v6", segments: null, createdAt: "2026-01-01T00:00:06.000Z" },
        { id: "m-08", role: "assistant", content: "v7", segments: null, createdAt: "2026-01-01T00:00:07.000Z" },
        { id: "m-09", role: "user", content: "v8", segments: null, createdAt: "2026-01-01T00:00:08.000Z" },
        { id: "m-10", role: "assistant", content: "v9", segments: null, createdAt: "2026-01-01T00:00:09.000Z" },
      ];
      for (const row of rows) {
        db.insert(messagesTable).values({ sessionId, ...row }).run();
      }

      // Page 1: initial tail load (limit=3, before=undefined -> scanFromTail = true: fromTailOffset=0 < start=7)
      const p1 = persistedMessageWindow(db, sessionId, 3);
      expect(p1.total).toBe(10);
      expect(p1.hasMore).toBe(true);
      expect(p1.messages.map((m) => [m.id, m.content])).toEqual([
        [`${sessionId}-7`, "v7"],
        [`${sessionId}-8`, "v8"],
        [`${sessionId}-9`, "v9"],
      ]);

      // Page 2: tail-side older page (before=7, limit=3 -> start=4, fromTailOffset=3 < 4 -> scanFromTail = true)
      const p2 = persistedMessageWindow(db, sessionId, 3, 7);
      expect(p2.total).toBe(10);
      expect(p2.hasMore).toBe(true);
      expect(p2.messages.map((m) => [m.id, m.content])).toEqual([
        [`${sessionId}-4`, "v4"],
        [`${sessionId}-5`, "v5"],
        [`${sessionId}-6`, "v6"],
      ]);

      // Page 3: head-side older page (before=4, limit=3 -> start=1, fromTailOffset=6 >= 1 -> scanFromTail = false)
      const p3 = persistedMessageWindow(db, sessionId, 3, 4);
      expect(p3.total).toBe(10);
      expect(p3.hasMore).toBe(true);
      expect(p3.messages.map((m) => [m.id, m.content])).toEqual([
        [`${sessionId}-1`, "v1"],
        [`${sessionId}-2`, "v2"],
        [`${sessionId}-3`, "v3"],
      ]);

      // Page 4: final oldest page (before=1, limit=3 -> start=0, end=1)
      const p4 = persistedMessageWindow(db, sessionId, 3, 1);
      expect(p4.total).toBe(10);
      expect(p4.hasMore).toBe(false);
      expect(p4.messages.map((m) => [m.id, m.content])).toEqual([
        [`${sessionId}-0`, "v0"],
      ]);

      // Boundary: before=0 or limit=0 returns empty slice with accurate total
      const emptyBefore = persistedMessageWindow(db, sessionId, 3, 0);
      expect(emptyBefore).toEqual({ messages: [], total: 10, hasMore: false });

      const emptyLimit = persistedMessageWindow(db, sessionId, 0);
      expect(emptyLimit).toEqual({ messages: [], total: 10, hasMore: true });
    } finally {
      sqlite.close();
    }
  });

  it("bounds summary pages by encoded bytes while preserving every message", async () => {
    const { db, sqlite } = await setupDb();
    try {
      const sessionId = "sess-summary-budget";
      const codePointCounts = [1, 150_000, 330_000, 100_000, 90_000, 1];
      for (const [index, count] of codePointCounts.entries()) {
        db.insert(messagesTable).values({
          id: `budget-${index}`,
          sessionId,
          role: "assistant",
          content: `message-${index}`,
          thinking: "💡".repeat(count),
          createdAt: `2026-01-01T00:00:0${index}.000Z`,
        }).run();
      }

      const latest = persistedMessageWindow(db, sessionId, 6, undefined, undefined, undefined, true);
      expect(latest.messages.map((message) => message.content)).toEqual(["message-3", "message-4", "message-5"]);
      expect(latest.total).toBe(6);
      expect(latest.hasMore).toBe(true);
      expect(latest.encodedMessages?.map((message) => JSON.parse(message))).toEqual(latest.messages);
      expect(Buffer.byteLength(latest.encodedMessages!.join(","))).toBeLessThan(1024 * 1024);

      const oversized = persistedMessageWindow(db, sessionId, 6, 3, undefined, undefined, true);
      expect(oversized.messages.map((message) => message.content)).toEqual(["message-2"]);
      expect(oversized.messages[0]?.thinking).toHaveLength(2 * codePointCounts[2]!);
      expect(oversized.hasMore).toBe(true);

      const oldest = persistedMessageWindow(db, sessionId, 6, 2, undefined, undefined, true);
      expect(oldest.messages.map((message) => message.content)).toEqual(["message-0", "message-1"]);
      expect(oldest.hasMore).toBe(false);

      const full = persistedMessageWindow(db, sessionId, 6);
      const explicitRange = persistedMessageWindow(db, sessionId, 6, undefined, undefined, 0, true);
      expect(explicitRange).toEqual(full);
      expect(full.messages).toEqual([...oldest.messages, ...oversized.messages, ...latest.messages]);
    } finally {
      sqlite.close();
    }
  });

  it("excludes excludeMessageId from both total and tail-scanned slices", async () => {
    const { db, sqlite } = await setupDb();
    try {
      const sessionId = "sess-pag-2";
      for (let i = 0; i < 6; i++) {
        db.insert(messagesTable).values({
          id: `m-${i}`,
          sessionId,
          role: i % 2 === 0 ? "user" : "assistant",
          content: `msg-${i}`,
          createdAt: `2026-01-01T00:00:0${i}.000Z`,
        }).run();
      }

      const result = persistedMessageWindow(db, sessionId, 2, undefined, "m-5");
      expect(result.total).toBe(5);
      expect(result.hasMore).toBe(true);
      expect(result.messages.map((m) => [m.id, m.content])).toEqual([
        [`${sessionId}-3`, "msg-3"],
        [`${sessionId}-4`, "msg-4"],
      ]);
    } finally {
      sqlite.close();
    }
  });

  it("uses idx_messages_session_visible without a temp B-tree for count and reverse pagination", async () => {
    const { db, sqlite } = await setupDb();
    try {
      const visibleWhere = and(
        eq(messagesTable.sessionId, "sess-plan"),
        sql`${messagesTable.role} <> 'tool'`,
        sql`not (${messagesTable.role} = 'system' and coalesce(${messagesTable.segments}, '') = ${sql.raw(`'"inline-terminal-receipt"'`)})`,
      );

      const countSql = db
        .select({ count: sql<number>`count(*)` })
        .from(messagesTable)
        .where(visibleWhere)
        .toSQL();
      const countPlan = sqlite
        .prepare(`EXPLAIN QUERY PLAN ${countSql.sql}`)
        .all(...(countSql.params as string[])) as Array<{ detail: string }>;
      expect(countPlan.some((row) => row.detail.includes("idx_messages_session_visible"))).toBe(true);

      const pageSql = db
        .select({
          id: messagesTable.id,
          role: messagesTable.role,
          content: messagesTable.content,
          hasMemoryProvenance: messageContextMetadataTable.hasMemoryProvenance,
        })
        .from(messagesTable)
        .leftJoin(messageContextMetadataTable, eq(messageContextMetadataTable.messageId, messagesTable.id))
        .where(visibleWhere)
        .orderBy(desc(messagesTable.createdAt), desc(messagesTable.id))
        .limit(5)
        .offset(0)
        .toSQL();
      const pagePlan = sqlite
        .prepare(`EXPLAIN QUERY PLAN ${pageSql.sql}`)
        .all(...(pageSql.params as string[])) as Array<{ detail: string }>;
      expect(pagePlan.some((row) => row.detail.includes("idx_messages_session_visible"))).toBe(true);
      expect(pagePlan.some((row) => row.detail.includes("USE TEMP B-TREE"))).toBe(false);
    } finally {
      sqlite.close();
    }
  });
});
