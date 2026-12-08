import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { WsControlPlane } from "./ws.js";
import type { AppConfig } from "./config.js";
import { openDatabase, migrateDatabase } from "./db/index.js";

function makeConfig(): AppConfig {
  return {
    port: 0,
    wsPort: 0,
    host: "127.0.0.1",
    logLevel: "silent",
    corsOrigin: "*",
    nodeEnv: "test",
    jwtSecret: "test-jwt-secret-for-ws-tests",
    ollamaUrl: "http://localhost:11434",
    ollamaModel: "test",
  };
}

interface NotificationEvent {
  type: string;
  sessionId: string;
  timestamp: string;
  payload: { id: string; title: string; body: string; sessionId?: string };
}

describe("WsControlPlane.publishChatNotification", () => {
  let plane: WsControlPlane;
  let close: () => void;
  let db: Awaited<ReturnType<typeof openDatabase>>["db"];

  beforeEach(async () => {
    const opened = await openDatabase(":memory:");
    migrateDatabase(opened.sqlite);
    close = () => opened.sqlite.close();
    db = opened.db;
    plane = new WsControlPlane(makeConfig(), db);
  });

  afterEach(() => close());

  it("broadcasts a notification event that carries the session identity", () => {
    const broadcast = vi.spyOn(plane, "broadcastToUser").mockImplementation(() => {});
    plane.publishChatNotification("user-1", {
      id: "notif-1",
      title: "Finished",
      body: "Turn complete",
      sessionId: "sess-1",
    });

    expect(broadcast).toHaveBeenCalledTimes(1);
    const [userId, raw] = broadcast.mock.calls[0]!;
    const event = raw as unknown as NotificationEvent;
    expect(userId).toBe("user-1");
    expect(event.type).toBe("notification");
    expect(event.sessionId).toBe("sess-1");
    expect(event.payload).toMatchObject({ id: "notif-1", title: "Finished", body: "Turn complete" });
    expect(Number.isNaN(Date.parse(event.timestamp))).toBe(false);
  });

  it("drops notifications that are not tied to a session", () => {
    const broadcast = vi.spyOn(plane, "broadcastToUser").mockImplementation(() => {});
    plane.publishChatNotification("user-1", { id: "notif-2", title: "T", body: "B" });
    expect(broadcast).not.toHaveBeenCalled();
  });
  it("retains owner-scoped notifications across gateway restarts and clears only the acknowledged event", () => {
    const notice = { id: "thread:one", title: "James", body: "Ready", synchronized: true as const };
    plane.onUserNotification = vi.fn();
    expect(plane.publishUserNotification("owner", notice)).toBe(true);
    expect(plane.onUserNotification).toHaveBeenCalledWith("owner", notice);
    expect(plane.publishUserNotification("owner", { ...notice, id: "thread:two" })).toBe(true);

    const restarted = new WsControlPlane(makeConfig(), db);
    const broadcast = vi.spyOn(restarted, "broadcastToUser").mockImplementation(() => {});
    restarted.onChatNotificationRead = vi.fn();
    restarted.readNotification("someone-else", notice.id);
    expect(broadcast).not.toHaveBeenCalled();
    restarted.readNotification("owner", notice.id);
    restarted.readNotification("owner", notice.id);
    const receipt = { id: notice.id, replaceId: notice.id, sessionId: "", read: true };
    expect(broadcast).toHaveBeenCalledExactlyOnceWith("owner", expect.objectContaining({
      type: "notification.cleared", payload: receipt,
    }));
    expect(restarted.onChatNotificationRead).toHaveBeenCalledExactlyOnceWith(receipt, "owner");
    expect(restarted.publishUserNotification("owner", { ...notice, title: "Thread finished" })).toBe(false);
    restarted.readNotification("owner", "thread:two");
    expect(broadcast).toHaveBeenCalledTimes(2);
  });
});
