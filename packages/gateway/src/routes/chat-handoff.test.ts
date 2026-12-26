import { and, lt } from "drizzle-orm";
import { expect, it } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { sessionEvents } from "../db/schema.js";
import { __chatTestUtils } from "./chat.js";

it("excludes durable Rust events from TypeScript replay and pruning", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    const types = ["rust.chat.message", "rust.chat.stream", "request", "done"];
    db.insert(sessionEvents).values(types.map((type, i) => ({
      sessionId: "s", logId: i + 1, type, payload: "{}", createdAt: 1,
    }))).run();
    const { nodeSessionEvent } = __chatTestUtils;
    const rows = () => db.select().from(sessionEvents).orderBy(sessionEvents.logId);
    expect(rows().where(nodeSessionEvent).all().map(row => row.type)).toEqual(["request", "done"]);
    db.delete(sessionEvents).where(and(nodeSessionEvent, lt(sessionEvents.logId, 4))).run();
    expect(rows().all().map(row => row.logId)).toEqual([1, 2, 4]);
  } finally {
    sqlite.close();
  }
});
