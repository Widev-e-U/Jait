import { and, lt } from "drizzle-orm";
import { expect, it } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { sessionEvents } from "../db/schema.js";
import { ChatSessionTurns } from "../services/chat-session-turns.js";
import { SessionStateService } from "../services/session-state.js";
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

it("retires an old Node marker only after a newer owner request in Rust", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  try {
    migrateDatabase(sqlite);
    sqlite.exec(`INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('u','owner','fixture','now','now');
      INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('s','u','now','now','active');`);
    const turns = new ChatSessionTurns(new SessionStateService(db));
    turns.begin("s", { turnId: "old", startedAt: new Date().toISOString(), mode: "agent", responseStyle: "normal" });
    const append = (logId: number, type: string, payload: object) => db.insert(sessionEvents)
      .values({ sessionId: "s", logId, type, payload: JSON.stringify(payload), createdAt: 1 }).run();
    append(1, "rust.chat.stream", { type: "request", authorUserId: "u" });
    append(2, "request", { type: "request", turnId: "old" });
    append(3, "rust.chat.stream", { type: "request", authorUserId: "other" });
    append(4, "rust.chat.stream", { type: "request", systemNotice: true });
    expect(turns.pending(db, () => false)).toHaveLength(1);
    append(5, "rust.chat.stream", { type: "request", authorUserId: "u" });
    expect(turns.pending(db, () => true)).toHaveLength(1);
    expect(turns.pending(db, () => false)).toHaveLength(0);
    expect(turns.snapshot("s").turn).toBeNull();
  } finally {
    sqlite.close();
  }
});
