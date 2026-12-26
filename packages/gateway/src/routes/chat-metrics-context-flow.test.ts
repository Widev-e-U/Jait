import { describe, expect, it } from "vitest";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { messages } from "../db/schema.js";
import { createServer } from "../server.js";
import { loadConfig } from "../config.js";
import { SessionService } from "../services/sessions.js";
import { UserService } from "../services/users.js";
import { signAuthToken } from "../security/http-auth.js";

const testConfig = {
  ...loadConfig(),
  port: 0,
  wsPort: 0,
  logLevel: "silent",
  nodeEnv: "test",
};

describe("session metrics view and context-flow index alignment", () => {
  it("computes real session-wide completion token speed via ?view=metrics across all persisted turns", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const user = userService.createUser("metrics-owner", "password123");
    const session = sessionService.create({ userId: user.id, name: "Speed Check" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);

    db.insert(messages).values([
      {
        id: "m0",
        sessionId: session.id,
        role: "user",
        content: "lorem ipsum 500",
        createdAt: "2026-12-23T12:35:06.000Z",
      },
      {
        id: "m1",
        sessionId: session.id,
        role: "assistant",
        content: "a".repeat(3465),
        thinking: "t".repeat(6930),
        contextFlow: JSON.stringify({
          provider: "jait",
          model: "muse-glimmer-1.5-30b",
          usageSummary: {
            durationMs: 10929,
            promptTokens: 10027,
            completionTokens: 2719,
            totalTokens: 12746,
            tokenUsageEstimated: false,
            requestCount: 1,
          },
          rounds: [],
        }),
        createdAt: "2026-12-23T12:35:14.000Z",
      },
      {
        id: "m2",
        sessionId: session.id,
        role: "user",
        content: "follow up",
        createdAt: "2026-12-23T12:36:28.000Z",
      },
      {
        id: "m3",
        sessionId: session.id,
        role: "assistant",
        content: "b".repeat(611),
        thinking: "t".repeat(535),
        contextFlow: JSON.stringify({
          provider: "jait",
          model: "muse-glimmer-1.5-30b",
          usageSummary: {
            durationMs: 8016,
            promptTokens: 21805,
            completionTokens: 1013,
            totalTokens: 22818,
            tokenUsageEstimated: false,
            requestCount: 2,
          },
          rounds: [],
        }),
        createdAt: "2026-12-23T12:36:29.000Z",
      },
    ]).run();

    const app = await createServer(testConfig, { db, sqlite, userService, sessionService });
    try {
      const response = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages?view=metrics`,
        headers: { authorization: `Bearer ${token}` },
      });

      expect(response.statusCode).toBe(200);
      const body = response.json() as {
        metrics?: {
          completionTokens: number;
          promptTokens: number;
          totalDurationMs: number;
          tokensPerSecond: number | null;
          textWritten: number;
          assistantTurns: number;
          tokenUsageEstimated: boolean;
        };
      };
      expect(body.metrics).toBeDefined();
      expect(body.metrics?.completionTokens).toBe(2719 + 1013);
      expect(body.metrics?.promptTokens).toBe(10027 + 21805);
      expect(body.metrics?.totalDurationMs).toBe(10929 + 8016);
      expect(body.metrics?.tokensPerSecond).toBeCloseTo((2719 + 1013) / ((10929 + 8016) / 1000), 5);
      expect(body.metrics?.textWritten).toBe(3465 + 6930 + 611 + 535);
      expect(body.metrics?.assistantTurns).toBe(2);
      expect(body.metrics?.tokenUsageEstimated).toBe(false);
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("resolves /context-flow by visible transcript index even when hidden tool rows exist and includes thinking in lazy enrichment", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const user = userService.createUser("trace-owner", "password123");
    const session = sessionService.create({ userId: user.id, name: "Trace Index" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);

    db.insert(messages).values([
      {
        id: "row-0",
        sessionId: session.id,
        role: "user",
        content: "run check",
        createdAt: "2026-12-23T12:00:00.000Z",
      },
      {
        id: "row-tool",
        sessionId: session.id,
        role: "tool",
        content: '{"ok":true}',
        createdAt: "2026-12-23T12:00:01.000Z",
      },
      {
        id: "row-1",
        sessionId: session.id,
        role: "assistant",
        content: "Short reply.",
        thinking: "Deep reasoning ".repeat(400),
        contextFlow: JSON.stringify({
          provider: "codex",
          model: "gpt-5",
          rounds: [{ round: 1, createdAt: "2026-12-23T12:00:02.000Z", model: "gpt-5", messages: [{ role: "user", content: "run check" }] }],
        }),
        createdAt: "2026-12-23T12:00:02.000Z",
      },
    ]).run();

    const app = await createServer(testConfig, { db, sqlite, userService, sessionService });
    try {
      // Visible messages are [row-0 (index 0), row-1 (index 1)] — row-tool is hidden.
      const listRes = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` },
      });
      expect(listRes.statusCode).toBe(200);
      expect((listRes.json() as { messages: Array<{ role: string }> }).messages.map((m) => m.role)).toEqual(["user", "assistant"]);

      const flowRes = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages/1/context-flow`,
        headers: { authorization: `Bearer ${token}` },
      });
      expect(flowRes.statusCode).toBe(200);
      const flowBody = flowRes.json() as { contextFlow: { provider: string; rounds: Array<{ metrics?: { completionTokens?: number } }> } | null };
      expect(flowBody.contextFlow?.provider).toBe("codex");
      // Thinking is ~6000 chars (~1500+ tokens), far above the ~4 tokens of "Short reply.".
      expect(flowBody.contextFlow?.rounds[0]?.metrics?.completionTokens ?? 0).toBeGreaterThan(500);
    } finally {
      await app.close();
      sqlite.close();
    }
  });
});
