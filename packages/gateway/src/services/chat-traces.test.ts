import { describe, expect, it } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { SessionService } from "./sessions.js";
import { ThreadService } from "./threads.js";
import { TeamChatService } from "./team-chat.js";
import { ChatTracesService } from "./chat-traces.js";
import { createChatTracesTool } from "../tools/chat-traces-tools.js";

describe("ChatTracesService", () => {
  it("resolves standalone agent threads directly and enforces ownership", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const threads = new ThreadService(db);
      const thread = threads.create({
        userId: "owner-1",
        personaAgentId: "agent-1",
        title: "Self-check run",
        providerId: "jait",
      });
      threads.addActivity(thread.id, "message", "Checked board", { role: "assistant", content: "Checked board" });

      const service = new ChatTracesService(sqlite);
      const owned = service.traces({ chatId: thread.id, userId: "owner-1" });
      expect(owned.found).toBe(true);
      expect(owned.session).toBeNull();
      expect(owned.counts).toEqual({ messages: 0, threads: 1, threadActivities: 1 });
      expect(owned.threads[0]?.id).toBe(thread.id);
      expect(owned.threads[0]?.activities[0]?.summary).toBe("Checked board");

      const foreign = service.traces({ chatId: thread.id, userId: "other-user" });
      expect(foreign.found).toBe(false);

      const tool = createChatTracesTool(service);
      const toolRes = await tool.execute({ chatId: thread.id }, {
        sessionId: "s", actionId: "a", projectRoot: "/p", requestedBy: "test", userId: "owner-1",
      });
      expect(toolRes.ok).toBe(true);
      expect(toolRes.message).toContain(`Thread ${thread.id}: 1 thread activit(ies).`);
    } finally {
      sqlite.close();
    }
  });

  it("explains how to read a team room id without leaking other users' rooms", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const sessions = new SessionService(db);
      const threads = new ThreadService(db);
      const team = new TeamChatService(db, sessions, threads);
      threads.savePersonaAgent("owner-1", {
        id: "lead", name: "Lead", persona: "Coordinate", avatar: "Lead", providerId: "jait",
        model: null, repositoryIds: [], skillIds: [], allowedTools: [], paused: false,
        schedule: { kind: "adaptive", rules: "" }, notificationChannels: [], notificationEvents: [],
      });
      const room = team.ensureRoom("owner-1", "lead");

      const service = new ChatTracesService(sqlite);
      const tool = createChatTracesTool(service);

      const ownedRes = await tool.execute({ chatId: room.id }, {
        sessionId: "s", actionId: "a", projectRoot: "/p", requestedBy: "test", userId: "owner-1",
      });
      expect(ownedRes.ok).toBe(false);
      expect(ownedRes.message).toContain("team room");
      expect(ownedRes.message).toContain('team.chat with action="get"');

      const foreignRes = await tool.execute({ chatId: room.id }, {
        sessionId: "s", actionId: "a", projectRoot: "/p", requestedBy: "test", userId: "other-user",
      });
      expect(foreignRes.ok).toBe(false);
      expect(foreignRes.message).not.toContain("team room");
    } finally {
      sqlite.close();
    }
  });
});
