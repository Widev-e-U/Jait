import { describe, expect, it } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { loadHistoryCheckpoint, saveHistoryCheckpoint } from "./chat-history-checkpoints.js";

async function fixture() {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  sqlite.exec(`
    INSERT INTO users (id, username, password_hash, created_at, updated_at) VALUES ('owner', 'owner', 'unused', '1', '1');
    INSERT INTO sessions (id, user_id, created_at, last_active_at) VALUES ('chat', 'owner', '1', '1');
    INSERT INTO messages (id, session_id, role, content, created_at) VALUES
      ('a', 'chat', 'user', 'goal', '1'),
      ('b', 'chat', 'assistant', 'work', '1'),
      ('c', 'chat', 'user', 'retained', '1'),
      ('d', 'chat', 'assistant', 'more work', '1'),
      ('e', 'chat', 'user', 'current request', '2');
  `);
  const save = (text: string, firstRetainedId = "c") => saveHistoryCheckpoint(db, "chat", "owner", {
    firstRetainedId, sourcePromptId: "e", summarizedPrompts: 1, summary: `[conversation-summary]\n${text}\n[/conversation-summary]`,
  });
  save("first");
  return { db, sqlite, save, load: () => loadHistoryCheckpoint(db, "chat", "owner") };
}

describe("chat history checkpoints", () => {
  it("isolates summaries and advances one boundary across appends and assistant updates", async () => {
    const { db, sqlite, save, load } = await fixture();
    expect(loadHistoryCheckpoint(db, "chat", "other")).toBeUndefined();
    expect(loadHistoryCheckpoint(db, "other", "owner")).toBeUndefined();
    sqlite.exec(`
      INSERT INTO messages (id, session_id, role, content, created_at) VALUES ('f', 'chat', 'assistant', 'partial', '3');
      UPDATE messages SET content = 'done' WHERE id = 'f';
    `);
    expect(load()).toMatchObject({ firstRetainedId: "c", summarizedPrompts: 1, summary: expect.stringContaining("first") });
    save("merged", "e");
    expect(load()).toMatchObject({ firstRetainedId: "e", summary: expect.stringContaining("merged") });
    const plain = "[conversation-summary]\nprior text\n[/conversation-summary]";
    sqlite.prepare("UPDATE chat_history_checkpoints SET summary = ?").run(plain);
    expect(load()?.summary).toBe(plain);
    sqlite.exec("UPDATE chat_history_checkpoints SET summary = 'bad data'");
    expect(load()).toBeUndefined();
    sqlite.exec("DELETE FROM sessions WHERE id = 'chat'");
    expect(sqlite.prepare("SELECT * FROM chat_history_checkpoints").all()).toHaveLength(0);
    sqlite.close();
  });

  it.each([
    "DELETE FROM messages WHERE id = 'a'",
    "DELETE FROM messages WHERE id = 'c'",
    "DELETE FROM messages WHERE id = 'e'",
    "UPDATE messages SET content = 'changed' WHERE id = 'e'",
    "UPDATE messages SET tool_calls = '[]' WHERE id = 'b'",
    "UPDATE messages SET created_at = '0' WHERE id = 'd'",
    "INSERT INTO messages (id, session_id, role, content, created_at) VALUES ('bb', 'chat', 'user', 'late', '1')",
  ])("invalidates after a source change: %s", async statement => {
    const { sqlite, load } = await fixture();
    expect(load()).toBeDefined();
    sqlite.exec(statement);
    expect(load()).toBeUndefined();
    sqlite.close();
  });
});
