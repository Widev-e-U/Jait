import { once } from "node:events";
import { createServer } from "node:http";
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import WebSocket from "ws";
import * as jose from "jose";
import { WsControlPlane } from "./ws.js";
import { ScreenShareService } from "@jait/screen-share";
import type { AppConfig } from "./config.js";
import { backgroundCommandMonitor } from "./services/background-command-monitor.js";
import type { BackgroundCommandResult } from "./services/background-command-monitor.js";
import { NodePermissionsService } from "./services/node-permissions.js";
import { openDatabase, migrateDatabase } from "./db/index.js";

const TEST_SECRET = "test-jwt-secret-for-ws-tests";

function makeConfig(overrides: Partial<AppConfig> = {}): AppConfig {
  return {
    port: 0,
    wsPort: 0,
    host: "127.0.0.1",
    logLevel: "silent",
    corsOrigin: "*",
    nodeEnv: "test",
    jwtSecret: TEST_SECRET,
    ollamaUrl: "http://localhost:11434",
    ollamaModel: "test",
    ...overrides,
  };
}

async function createToken(
  sub: string,
  secret = TEST_SECRET,
): Promise<string> {
  const key = new TextEncoder().encode(secret);
  return new jose.SignJWT({ sub })
    .setProtectedHeader({ alg: "HS256" })
    .setIssuedAt()
    .setExpirationTime("1h")
    .sign(key);
}

/** Collects WS messages into a queue so we never miss one */
function createMessageCollector(ws: WebSocket) {
  const queue: unknown[] = [];
  const waiters: Array<(msg: unknown) => void> = [];

  ws.on("message", (raw) => {
    const parsed = JSON.parse(raw.toString());
    const waiter = waiters.shift();
    if (waiter) {
      waiter(parsed);
    } else {
      queue.push(parsed);
    }
  });

  return {
    /** Get the next message, waiting up to `ms` milliseconds */
    next(ms = 3000): Promise<any> {
      const queued = queue.shift();
      if (queued) return Promise.resolve(queued);
      return new Promise((resolve, reject) => {
        const waiter = (msg: unknown) => { clearTimeout(timer); resolve(msg); };
        const timer = setTimeout(() => {
          const index = waiters.indexOf(waiter);
          if (index >= 0) waiters.splice(index, 1);
          reject(new Error("WS message timeout"));
        }, ms);
        waiters.push(waiter);
      });
    },
    /** Check if a message arrives within `ms` — returns null if not */
    async maybeNext(ms = 500): Promise<any | null> {
      const queued = queue.shift();
      if (queued) return queued;
      return new Promise((resolve) => {
        const waiter = (msg: unknown) => { clearTimeout(timer); resolve(msg); };
        const timer = setTimeout(() => {
          const index = waiters.indexOf(waiter);
          if (index >= 0) waiters.splice(index, 1);
          resolve(null);
        }, ms);
        waiters.push(waiter);
      });
    },
    /** Shallow copy of the messages currently queued (no blocking) */
    peekAll(): unknown[] {
      return [...queue];
    },
    /** Remove and return the message at `index` from the queue */
    removeAt(index: number): unknown {
      return queue.splice(index, 1)[0];
    },
  };
}

function waitForOpen(ws: WebSocket): Promise<void> {
  return new Promise((resolve, reject) => {
    if (ws.readyState === WebSocket.OPEN) return resolve();
    ws.once("open", resolve);
    ws.once("error", reject);
  });
}

function openWs(port: number, opts?: { token?: string; headers?: Record<string, string> }) {
  const url = opts?.token
    ? `ws://127.0.0.1:${port}?token=${opts.token}`
    : `ws://127.0.0.1:${port}`;
  const ws = new WebSocket(url, { headers: opts?.headers });
  const collector = createMessageCollector(ws);
  return { ws, collector };
}

/**
 * Grant capabilities to a node over the WS API. Drains the resulting
 * `nodes.permissions` broadcast so callers can then assert on op dispatch.
 */
async function grantPermissions(
  remote: { ws: WebSocket; collector: ReturnType<typeof createMessageCollector> },
  nodeId: string,
  grants: Record<string, boolean>,
): Promise<void> {
  remote.ws.send(
    JSON.stringify({ type: "nodes.update-permissions", payload: { nodeId, grants } }),
  );
  // Wait until a `nodes.permissions` broadcast reflecting the applied grants is
  // queued. The update is processed synchronously, but a stale snapshot (e.g.
  // from node registration) may already be queued, so we scan the queue for the
  // target node's updated grant values. Stale snapshots for the target node are
  // removed so the loop makes progress; all unrelated messages (fs.node-registered,
  // node.updated, …) are left untouched for the rest of the test to consume.
  for (;;) {
    const queue = remote.collector.peekAll();
    let madeProgress = false;
    for (let i = 0; i < queue.length; i++) {
      const msg = queue[i] as any;
      if (msg.type !== "nodes.permissions") continue;
      const node = (msg.payload?.nodes ?? []).find(
        (n: any) => n.id === nodeId || n.nodeId === nodeId,
      );
      if (!node) continue;
      const perms = node.permissions ?? node;
      const matches = Object.entries(grants).every(
        ([cap, expected]) => perms[cap] === expected,
      );
      remote.collector.removeAt(i);
      if (matches) return;
      // Stale snapshot for the target node — drop it and re-scan.
      madeProgress = true;
      break;
    }
    if (!madeProgress) await new Promise((r) => setTimeout(r, 30));
  }
}

/** Pull the next `nodes.permissions` broadcast, skipping unrelated messages. */
async function nextNodesPermissions(
  remote: { ws: WebSocket; collector: ReturnType<typeof createMessageCollector> },
): Promise<any> {
  for (;;) {
    const msg = await remote.collector.next(3000);
    if (msg.type === "nodes.permissions") return msg;
  }
}

describe("WsControlPlane shared HTTP port", () => {
  it("opens the Android sidebar's live connection with an explicit token", async () => {
    const plane = new WsControlPlane(makeConfig());
    const server = createServer();
    const androidOrigin = "https://localhost";
    const userId = "android-owner";
    const token = await createToken(userId);
    plane.isValidUser = (id) => id === userId;
    plane.getStreamingSessionIds = (owner) => owner === userId ? ["background-chat"] : [];
    plane.start(server);
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Missing test port");
    const base = `ws://127.0.0.1:${address.port}/?surface=mobile`;
    const sockets: WebSocket[] = [];
    const open = (origin: string, query = "", cookie?: string) => {
      const ws = new WebSocket(`${base}${query}`, { origin, headers: cookie ? { Cookie: cookie } : undefined });
      sockets.push(ws);
      return ws;
    };
    try {
      const ws = open(androidOrigin, `&token=${token}`);
      const collector = createMessageCollector(ws);
      await waitForOpen(ws);
      ws.send(JSON.stringify({ type: "resource.subscribe", payload: { resource: "root:/streaming-sessions" } }));
      expect(await collector.next()).toMatchObject({ type: "session.created", payload: { authenticated: true } });
      expect(await collector.next()).toMatchObject({
        type: "session.streaming-snapshot",
        payload: { sessionIds: ["background-chat"] },
      });
      plane.broadcastToUser(userId, {
        type: "session.streaming",
        sessionId: "background-chat",
        timestamp: new Date().toISOString(),
        payload: { sessionId: "background-chat", streaming: false },
      });
      expect(await collector.next()).toMatchObject({ type: "session.streaming", payload: { streaming: false } });
      const session = { id: "background-chat", title: "Updated from another device" };
      plane.broadcastToUser(userId, {
        type: "chat.updated",
        sessionId: session.id,
        timestamp: new Date().toISOString(),
        payload: { session },
      });
      expect(await collector.next()).toMatchObject({ type: "chat.updated", payload: { session } });

      const cookie = `jait_token=${token}`;
      const deletedUserToken = await createToken("deleted-user");
      for (const [origin, query] of [
        [androidOrigin, ""],
        [androidOrigin, "&token="],
        [androidOrigin, "&token=invalid"],
        [androidOrigin, `&token=${deletedUserToken}`],
        ["https://other.example", `&token=${token}`],
      ] as const) {
        await expect(waitForOpen(open(origin, query, cookie))).rejects.toThrow("Unexpected server response: 403");
      }
    } finally {
      for (const ws of sockets) ws.terminate();
      plane.stop();
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  });
});

describe("WsControlPlane", () => {
  let plane: WsControlPlane;
  let port: number;
  let db: Awaited<ReturnType<typeof openDatabase>>["db"];

  beforeEach(async () => {
    const config = makeConfig({ wsPort: 0 });
    const opened = await openDatabase(":memory:");
    db = opened.db;
    migrateDatabase(opened.sqlite);
    plane = new WsControlPlane(config, db);
    plane.canAccessTerminal = (_id, user) => Boolean(user);
    plane.canAccessConsent = (_id, user) => Boolean(user);
    plane.start();
    const addr = (plane as any).wss?.address();
    port = typeof addr === "object" ? addr.port : 0;
    expect(port).toBeGreaterThan(0);
  });

  it("routes Messenger requests only to the enabled owner's browser and rejects forged results", async () => {
    const registered = vi.spyOn(plane.messenger, "register");
    const alice = openWs(port, { token: await createToken("alice") });
    const bob = openWs(port, { token: await createToken("bob") });
    try {
      await Promise.all([waitForOpen(alice.ws), waitForOpen(bob.ws)]);
      await alice.collector.next(); await bob.collector.next();
      alice.ws.send(JSON.stringify({ type: "messenger.register", payload: { enabled: true } }));
      await vi.waitFor(() => expect(registered).toHaveBeenCalledOnce());
      const response = plane.messenger.request("alice", { action: "status" });
      const request = await alice.collector.next();
      expect(request.type).toBe("messenger.request");
      const done = vi.fn(); void response.then(done);
      bob.ws.send(JSON.stringify({ type: "messenger.result", payload: { requestId: request.payload.requestId, result: { ok: true, message: "forged" } } }));
      await new Promise(resolve => setTimeout(resolve, 20));
      expect(done).not.toHaveBeenCalled();
      alice.ws.send(JSON.stringify({ type: "messenger.result", payload: { requestId: request.payload.requestId, result: { ok: true, message: "connected" } } }));
      expect((await response).message).toBe("connected");
      expect((await plane.messenger.request("bob", { action: "status" })).ok).toBe(false);
      const revoked = plane.messenger.request("alice", { action: "status" });
      await alice.collector.next();
      alice.ws.send(JSON.stringify({ type: "messenger.register", payload: { enabled: false } }));
      expect((await revoked).ok).toBe(false);
    } finally { alice.ws.close(); bob.ws.close(); }
  });

  it("allows only the gateway owner to manage gateway permissions", () => {
    expect(plane.canAccessNode?.("gateway", "owner")).toBe(false);
    plane.isGatewayOwner = userId => userId === "owner";
    expect(plane.canAccessNode?.("gateway", "owner")).toBe(true);
    expect(plane.canAccessNode?.("gateway", "other-user")).toBe(false);
    expect(plane.canAccessNode?.("gateway", null)).toBe(false);
    expect(plane.canAccessNode?.("unowned-remote", "owner")).toBe(false);
  });

  afterEach(() => {
    plane.stop();
  });

  it("restores only the authenticated owner's halt state on subscription", async () => {
    plane.getAgentControlState = userId => ({ halted: userId === "halted-owner", reason: userId, haltedAt: null, updatedAt: null });
    for (const userId of ["halted-owner", "other-owner"]) {
      const token = await createToken(userId);
      const { ws, collector } = openWs(port, { token });
      try {
        await waitForOpen(ws);
        await collector.next();
        ws.send(JSON.stringify({ type: "resource.subscribe", payload: { resource: "root:/agent-control" } }));
        let snapshot = await collector.next();
        while (snapshot.type !== "agent.halted") snapshot = await collector.next();
        expect(snapshot.payload).toMatchObject({ halted: userId === "halted-owner", reason: userId });
      } finally { ws.close(); }
    }
  });

  it("accepts connection and sends session.created on connect", async () => {
    const { ws, collector } = openWs(port);
    await waitForOpen(ws);

    const msg = await collector.next();
    expect(msg.type).toBe("session.created");
    expect(msg.payload.clientId).toBeTruthy();
    ws.close();
  });

  it("clientCount increments and decrements on connect/disconnect", async () => {
    expect(plane.clientCount).toBe(0);

    const { ws, collector } = openWs(port);
    await waitForOpen(ws);
    await collector.next(); // consume session.created

    expect(plane.clientCount).toBe(1);

    ws.close();
    await new Promise((r) => setTimeout(r, 150));
    expect(plane.clientCount).toBe(0);
  });

  describe("authentication", () => {
    it("authenticates via query-string token (async — verified by subscribe)", async () => {
      // authenticateClient is async and non-awaited in the connection handler,
      // so the initial session.created may show authenticated=false.
      // We verify auth completed by successfully subscribing.
      const token = await createToken("user-1");
      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);

      await collector.next(); // initial session.created (may be false)

      // Give the async auth time to complete
      await new Promise((r) => setTimeout(r, 100));

      // Subscribe should succeed (no UNAUTHORIZED error)
      ws.send(JSON.stringify({ type: "subscribe", sessionId: "s1" }));
      const subMsg = await collector.next();
      expect(subMsg.type).toBe("session.created");
      expect(subMsg.payload.subscribed).toBe(true);
      ws.close();
    });

    it("authenticates via Authorization header (async — verified by subscribe)", async () => {
      const token = await createToken("user-2");
      const { ws, collector } = openWs(port, {
        headers: { Authorization: `Bearer ${token}` },
      });
      await waitForOpen(ws);

      await collector.next(); // initial session.created

      await new Promise((r) => setTimeout(r, 100));

      ws.send(JSON.stringify({ type: "subscribe", sessionId: "s2" }));
      const subMsg = await collector.next();
      expect(subMsg.type).toBe("session.created");
      expect(subMsg.payload.subscribed).toBe(true);
      ws.close();
    });

    it("authenticates via 'authenticate' message", async () => {
      const token = await createToken("user-3");
      const { ws, collector } = openWs(port);
      await waitForOpen(ws);

      const initial = await collector.next();
      expect(initial.type).toBe("session.created");
      expect(initial.payload.authenticated).toBe(false);

      // Send authenticate message
      ws.send(JSON.stringify({ type: "authenticate", token }));
      const authMsg = await collector.next();
      expect(authMsg.type).toBe("session.created");
      expect(authMsg.payload.authenticated).toBe(true);
      expect(authMsg.payload.userId).toBe("user-3");
      ws.close();
    });

    it("rejects invalid token in non-dev mode", async () => {
      const { ws } = openWs(port, { token: "bad-token" });
      await waitForOpen(ws);

      await new Promise<void>((resolve) => {
        ws.on("close", () => resolve());
        if (ws.readyState === WebSocket.CLOSED) resolve();
        setTimeout(resolve, 2000);
      });
      expect(ws.readyState).toBe(WebSocket.CLOSED);
    });

    it("keeps development connections unauthenticated until login", async () => {
      plane.stop();
      const devConfig = makeConfig({ nodeEnv: "development", wsPort: 0 });
      plane = new WsControlPlane(devConfig);
      plane.start();
      const devAddr = (plane as any).wss?.address();
      const devPort = typeof devAddr === "object" ? devAddr.port : 0;

      const { ws, collector } = openWs(devPort);
      await waitForOpen(ws);

      const msg = await collector.next();
      expect(msg.type).toBe("session.created");
      expect(msg.payload.authenticated).toBe(false);
      ws.close();
    });
  });

  describe("subscribe", () => {
    it("rejects subscribe when not authenticated (non-dev mode)", async () => {
      const { ws, collector } = openWs(port);
      await waitForOpen(ws);
      await collector.next(); // consume session.created

      ws.send(JSON.stringify({ type: "subscribe", sessionId: "s1" }));
      const msg = await collector.next();
      expect(msg.type).toBe("error");
      expect(msg.payload.code).toBe("UNAUTHORIZED");
      ws.close();
    });

    it("allows subscribe after authentication", async () => {
      const token = await createToken("user-sub");
      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next(); // initial session.created

      // Wait for async token auth to complete
      await new Promise((r) => setTimeout(r, 100));

      ws.send(
        JSON.stringify({
          type: "subscribe",
          sessionId: "session-123",
          deviceId: "dev-1",
        }),
      );
      const msg = await collector.next();
      expect(msg.type).toBe("session.created");
      expect(msg.payload.subscribed).toBe(true);
      expect(msg.sessionId).toBe("session-123");
      ws.close();
    });
  });

  describe("broadcast", () => {
    it("broadcasts to subscribed clients only", async () => {
      const token = await createToken("user-b");

      // Client 1 → session-a
      const c1 = openWs(port, { token });
      await waitForOpen(c1.ws);
      await c1.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      c1.ws.send(JSON.stringify({ type: "subscribe", sessionId: "session-a" }));
      await c1.collector.next(); // subscribe ack

      // Client 2 → session-b
      const c2 = openWs(port, { token });
      await waitForOpen(c2.ws);
      await c2.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      c2.ws.send(JSON.stringify({ type: "subscribe", sessionId: "session-b" }));
      await c2.collector.next(); // subscribe ack

      // Broadcast to session-a
      plane.broadcast("session-a", {
        type: "action.started",
        sessionId: "session-a",
        timestamp: new Date().toISOString(),
        payload: { msg: "hello" },
      });

      // ws1 should get the message
      const received = await c1.collector.next();
      expect(received.type).toBe("action.started");
      expect(received.payload.msg).toBe("hello");

      // ws2 should NOT get a message
      const noMsg = await c2.collector.maybeNext(500);
      expect(noMsg).toBeNull();

      c1.ws.close();
      c2.ws.close();
    });

    it("broadcastAll sends to all connected clients", async () => {
      const token = await createToken("user-all");

      const c1 = openWs(port, { token });
      await waitForOpen(c1.ws);
      await c1.collector.next();

      const c2 = openWs(port, { token });
      await waitForOpen(c2.ws);
      await c2.collector.next();

      plane.broadcastAll({
        type: "session.updated",
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { broadcast: true },
      });

      const [msg1, msg2] = await Promise.all([
        c1.collector.next(),
        c2.collector.next(),
      ]);
      expect(msg1.payload.broadcast).toBe(true);
      expect(msg2.payload.broadcast).toBe(true);

      c1.ws.close();
      c2.ws.close();
    });

    it("broadcasts streaming lifecycle updates to every client for the user", async () => {
      const token = await createToken("user-streaming-broadcast");
      const otherToken = await createToken("other-streaming-user");
      const first = openWs(port, { token });
      const second = openWs(port, { token });
      const other = openWs(port, { token: otherToken });

      await Promise.all([waitForOpen(first.ws), waitForOpen(second.ws), waitForOpen(other.ws)]);
      await Promise.all([
        first.collector.next(),
        second.collector.next(),
        other.collector.next(),
      ]);

      plane.broadcastToUser("user-streaming-broadcast", {
        type: "session.streaming",
        sessionId: "background-session",
        timestamp: new Date().toISOString(),
        payload: { sessionId: "background-session", streaming: false },
      });

      const [firstUpdate, secondUpdate] = await Promise.all([
        first.collector.next(),
        second.collector.next(),
      ]);
      expect(firstUpdate.payload).toEqual({ sessionId: "background-session", streaming: false });
      expect(secondUpdate.payload).toEqual({ sessionId: "background-session", streaming: false });
      expect(await other.collector.maybeNext(500)).toBeNull();

      first.ws.close();
      second.ws.close();
      other.ws.close();
    });
  });


  describe("consent messages", () => {
    it("routes consent.approve to onConsentApprove callback", async () => {
      const token = await createToken("user-consent-approve");
      const onApprove = new Promise<string>((resolve) => {
        plane.onConsentApprove = (requestId) => resolve(requestId);
      });

      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next();
      await new Promise((r) => setTimeout(r, 100));

      ws.send(JSON.stringify({ type: "consent.approve", requestId: "req-1" }));
      await expect(onApprove).resolves.toBe("req-1");
      ws.close();
    });

    it("routes consent.reject to onConsentReject callback with reason", async () => {
      const token = await createToken("user-consent-reject");
      const onReject = new Promise<{ requestId: string; reason?: string }>((resolve) => {
        plane.onConsentReject = (requestId, reason) => resolve({ requestId, reason });
      });

      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next();
      await new Promise((r) => setTimeout(r, 100));

      ws.send(JSON.stringify({ type: "consent.reject", requestId: "req-2", reason: "No" }));
      await expect(onReject).resolves.toEqual({ requestId: "req-2", reason: "No" });
      ws.close();
    });
  });

  describe("multi-device synchronization", () => {
    it("requires a unique device name on both registration paths, including offline devices", async () => {
      const permissions = new NodePermissionsService(db);
      permissions.ensureNodeSeen({ id: "first-pc", name: "Desktop (Win32)", platform: "windows", role: "desktop" }, "naming-owner");
      permissions.updatePermissions("first-pc", { terminal: true });
      const token = await createToken("naming-owner");
      const connect = async () => {
        const client = openWs(port, { token });
        await waitForOpen(client.ws);
        await client.collector.next();
        return client;
      };
      const first = await connect();
      const second = await connect();
      const register = async (client: typeof first, type: string, id: string, name: string) => {
        client.ws.send(JSON.stringify({ type, payload: {
          id, name, platform: "windows", confirmRegistration: true,
        } }));
        for (;;) {
          const message = await client.collector.next();
          if (message.type === "node.registration") return message.payload;
        }
      };

      try {
        expect(await register(first, "node.hello", "first-pc", "Desktop (Win32)"))
          .toMatchObject({ ok: false, code: "INVALID_DEVICE_NAME" });
        expect(await register(first, "fs.register-node", "first-pc", "Desktop (Win32)"))
          .toMatchObject({ ok: false, code: "INVALID_DEVICE_NAME" });
        expect(plane.getFsNodes().some(node => node.id === "first-pc")).toBe(false);

        expect(await register(first, "fs.register-node", "first-pc", "Office PC"))
          .toEqual({ id: "first-pc", name: "Office PC", ok: true });
        first.ws.close();
        await vi.waitFor(() => expect(plane.getFsNodes().some(node => node.id === "first-pc")).toBe(false));

        for (const type of ["node.hello", "fs.register-node"]) {
          expect(await register(second, type, "second-pc", "  OFFICE   pc  "))
            .toMatchObject({ ok: false, code: "DEVICE_NAME_TAKEN" });
        }
        expect(plane.getFsNodes().some(node => node.id === "second-pc")).toBe(false);
        expect(await register(second, "fs.register-node", "second-pc", "Studio PC"))
          .toEqual({ id: "second-pc", name: "Studio PC", ok: true });

        expect(await register(second, "fs.register-node", "first-pc", "Office PC"))
          .toEqual({ id: "first-pc", name: "Office PC", ok: true });
        second.ws.send(JSON.stringify({ type: "nodes.list" }));
        expect((await nextNodesPermissions(second)).payload.nodes)
          .toEqual(expect.arrayContaining([expect.objectContaining({ id: "first-pc", name: "Office PC", permissions: expect.objectContaining({ terminal: true }) })]));
      } finally {
        first.ws.close();
        second.ws.close();
      }
    });

    it("relays screen-share signals only between approved session participants", async () => {
      const token = await createToken("user-screen-share");
      const screenShare = new ScreenShareService();
      for (const id of ["host-device", "viewer-device", "outsider-device"]) {
        screenShare.registerDevice({ id, name: id, platform: "web", authorized: true, capabilities: [] });
      }
      const session = screenShare.startShare({
        hostDeviceId: "host-device", viewerDeviceIds: ["viewer-device"],
        initiatedBy: "agent", requireConsent: true,
      });
      plane.screenShareSessionLookup = (id) => screenShare.getSession(id);
      const connect = async (deviceId: string) => {
        const client = openWs(port, { token });
        await waitForOpen(client.ws);
        await client.collector.next();
        client.ws.send(JSON.stringify({ type: "subscribe", sessionId: "chat", deviceId }));
        await client.collector.next();
        return client;
      };
      const host = await connect("host-device");
      const viewer = await connect("viewer-device");
      const outsider = await connect("outsider-device");
      const offer = (id = session.id) => JSON.stringify({ type: "screen-share:offer", payload: {
        sessionId: id, hostDeviceId: "host-device", sdp: "fake-sdp",
      } });
      try {
        host.ws.send(offer());
        expect(await viewer.collector.maybeNext(200)).toBeNull(); // Await host consent.
        screenShare.resolveApproval(session.id, true);
        outsider.ws.send(offer());
        expect(await viewer.collector.maybeNext(200)).toBeNull(); // A non-member cannot inject signals.
        host.ws.send(offer());
        const relayed = await viewer.collector.next();
        expect(relayed.type).toBe("screen-share:offer");
        expect(relayed.payload.sdp).toBe("fake-sdp");
        expect(await host.collector.maybeNext(200)).toBeNull();
        expect(await outsider.collector.maybeNext(200)).toBeNull();
        host.ws.send(offer("unknown-session"));
        expect(await viewer.collector.maybeNext(200)).toBeNull();
        screenShare.stopShare(session.id);
        host.ws.send(offer());
        expect(await viewer.collector.maybeNext(200)).toBeNull();
      } finally {
        host.ws.close(); viewer.ws.close(); outsider.ws.close();
      }
    });

    it("binds legacy start and stop requests to the real share and host consent", async () => {
      const token = await createToken("user-screen-share-lifecycle");
      const shares = new ScreenShareService();
      for (const id of ["host", "viewer", "outsider"]) {
        shares.registerDevice({ id, name: id, platform: "web", authorized: true, capabilities: [] });
      }
      const session = shares.startShare({
        hostDeviceId: "host", viewerDeviceIds: ["viewer"], chatId: "owned-chat",
        initiatedBy: "agent", requireConsent: true, reason: "Please share",
      });
      plane.screenShareSessionLookup = id => shares.getSession(id);
      plane.canAccessSession = (id, user) => id === "owned-chat" && user === "user-screen-share-lifecycle";
      // This case tests lifecycle scoping with an already-granted node.
      const permission = vi.spyOn(plane as unknown as { permissionDeniedError: () => Error | null }, "permissionDeniedError").mockReturnValue(null);
      const stopped = vi.fn();
      plane.onScreenShareStop = stopped;
      const connect = async (deviceId: string) => {
        const client = openWs(port, { token });
        await waitForOpen(client.ws);
        await client.collector.next();
        client.ws.send(JSON.stringify({ type: "subscribe", deviceId }));
        await client.collector.next();
        return client;
      };
      const host = await connect("host");
      const viewer = await connect("viewer");
      const outsider = await connect("outsider");
      try {
        const request = { type: "screen-share:start-request", payload: {
          sessionId: session.id, hostDeviceId: "host", initiatedBy: "user", requireConsent: false, chatId: "forged",
        } };
        outsider.ws.send(JSON.stringify(request));
        expect(await host.collector.maybeNext(100)).toBeNull();
        viewer.ws.send(JSON.stringify({ ...request, payload: { ...request.payload, sessionId: "unknown" } }));
        expect(await host.collector.maybeNext(100)).toBeNull();
        viewer.ws.send(JSON.stringify(request));
        const delivered = await host.collector.next();
        expect(delivered.payload).toMatchObject({
          sessionId: session.id, hostDeviceId: "host", viewerDeviceIds: ["viewer"],
          initiatedBy: "agent", requireConsent: true, chatId: "owned-chat",
        });
        outsider.ws.send(JSON.stringify({ type: "screen-share:stop-request", payload: { sessionId: session.id } }));
        viewer.ws.send(JSON.stringify({ type: "screen-share:stop-request", payload: { sessionId: session.id } }));
        await new Promise(resolve => setTimeout(resolve, 100));
        expect(stopped).not.toHaveBeenCalled();
        host.ws.send(JSON.stringify({ type: "screen-share:stop-request", payload: { sessionId: session.id } }));
        await vi.waitFor(() => expect(stopped).toHaveBeenCalledWith(session.id));
      } finally {
        permission.mockRestore();
        host.ws.close(); viewer.ws.close(); outsider.ws.close();
      }
    });

    it("does not deliver chat-owned signaling to another user's matching device id", async () => {
      const shares = new ScreenShareService();
      for (const id of ["host", "viewer"]) {
        shares.registerDevice({ id, name: id, platform: "web", authorized: true, capabilities: [] });
      }
      const session = shares.startShare({ hostDeviceId: "host", viewerDeviceIds: ["viewer"], chatId: "private" });
      plane.screenShareSessionLookup = id => shares.getSession(id);
      plane.canAccessSession = (id, user) => id === "private" && user === "alice";
      const connect = async (user: string, deviceId: string) => {
        const client = openWs(port, { token: await createToken(user) });
        await waitForOpen(client.ws);
        await client.collector.next();
        client.ws.send(JSON.stringify({ type: "subscribe", deviceId }));
        await client.collector.next();
        return client;
      };
      const host = await connect("alice", "host");
      const viewer = await connect("alice", "viewer");
      const attacker = await connect("bob", "viewer");
      try {
        host.ws.send(JSON.stringify({ type: "screen-share:offer", payload: {
          sessionId: session.id, hostDeviceId: "host", sdp: "offer",
        } }));
        expect((await viewer.collector.next()).payload.sdp).toBe("offer");
        expect(await attacker.collector.maybeNext(100)).toBeNull();
        attacker.ws.send(JSON.stringify({ type: "screen-share:answer", payload: {
          sessionId: session.id, viewerDeviceId: "viewer", sdp: "forged",
        } }));
        expect(await host.collector.maybeNext(100)).toBeNull();
        plane.broadcastScreenShareState(session);
        expect((await viewer.collector.next()).type).toBe("screen-share:state-update");
        expect((await host.collector.next()).type).toBe("screen-share:state-update");
        expect(await attacker.collector.maybeNext(100)).toBeNull();
        plane.sendScreenShareStartRequest(session.id, "host", ["viewer"], { chatId: "private" });
        expect((await viewer.collector.next()).type).toBe("screen-share:start-request");
        expect((await host.collector.next()).type).toBe("screen-share:start-request");
        expect(await attacker.collector.maybeNext(100)).toBeNull();
      } finally {
        host.ws.close(); viewer.ws.close(); attacker.ws.close();
      }
    });

    it("routes each viewer's offer and ICE only to its peer", async () => {
      const token = await createToken("user-screen-share-peers");
      const shares = new ScreenShareService();
      for (const id of ["host", "viewer-a", "viewer-b", "outsider"]) {
        shares.registerDevice({ id, name: id, platform: "web", authorized: true, capabilities: [] });
      }
      const session = shares.startShare({ hostDeviceId: "host", viewerDeviceIds: ["viewer-a", "viewer-b"] });
      plane.screenShareSessionLookup = id => shares.getSession(id);
      const connect = async (deviceId: string) => {
        const client = openWs(port, { token });
        await waitForOpen(client.ws);
        await client.collector.next();
        client.ws.send(JSON.stringify({ type: "subscribe", deviceId }));
        await client.collector.next();
        return client;
      };
      const host = await connect("host");
      const a = await connect("viewer-a");
      const b = await connect("viewer-b");
      const outsider = await connect("outsider");
      try {
        const send = (client: typeof host, type: string, payload: Record<string, unknown>) =>
          client.ws.send(JSON.stringify({ type, payload: { sessionId: session.id, ...payload } }));
        send(host, "screen-share:offer", { hostDeviceId: "host", toDeviceId: "viewer-a", sdp: "offer-a" });
        expect((await a.collector.next()).payload.sdp).toBe("offer-a");
        expect(await b.collector.maybeNext(100)).toBeNull();
        send(host, "screen-share:offer", { hostDeviceId: "host", sdp: "ambiguous" });
        send(host, "screen-share:offer", { hostDeviceId: "host", toDeviceId: "outsider", sdp: "invalid" });
        expect(await a.collector.maybeNext(100)).toBeNull();
        expect(await outsider.collector.maybeNext(100)).toBeNull();
        send(a, "screen-share:ice-candidate", { fromDeviceId: "viewer-a", candidate: "a-ice" });
        expect((await host.collector.next()).payload.candidate).toBe("a-ice");
        expect(await b.collector.maybeNext(100)).toBeNull();
        send(host, "screen-share:ice-candidate", { fromDeviceId: "host", toDeviceId: "viewer-b", candidate: "b-ice" });
        expect((await b.collector.next()).payload.candidate).toBe("b-ice");
        expect(await a.collector.maybeNext(100)).toBeNull();
      } finally {
        host.ws.close(); a.ws.close(); b.ws.close(); outsider.ws.close();
      }
    });

    it("reports UI state updates with fallback to subscribed session and sender client id", async () => {
      const token = await createToken("user-ui-state");
      const updatePromise = new Promise<{ sessionId: string; key: string; value: unknown | null; clientId: string }>((resolve) => {
        plane.onUIStateUpdate = (sessionId, key, value, clientId) => resolve({ sessionId, key, value, clientId });
      });

      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      const connected = await collector.next();
      const connectedClientId = connected.payload.clientId;
      await new Promise((r) => setTimeout(r, 100));

      ws.send(JSON.stringify({ type: "subscribe", sessionId: "ui-session-1", deviceId: "ui-device" }));
      await collector.next();

      ws.send(
        JSON.stringify({
          type: "ui.state",
          payload: {
            key: "jobs.drawer.open",
            value: false,
          },
        }),
      );

      await expect(updatePromise).resolves.toEqual({
        sessionId: "ui-session-1",
        key: "jobs.drawer.open",
        value: false,
        clientId: connectedClientId,
      });

      ws.close();
    });

    it("rejects UI state writes outside the subscribed session", async () => {
      const token = await createToken("user-ui-isolation");
      const onUIStateUpdate = vi.fn();
      plane.onUIStateUpdate = onUIStateUpdate;

      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next();
      await new Promise((resolve) => setTimeout(resolve, 100));

      ws.send(JSON.stringify({ type: "subscribe", sessionId: "ui-session-a" }));
      await collector.next();

      ws.send(JSON.stringify({
        type: "ui.state",
        payload: {
          sessionId: "ui-session-b",
          key: "todo_list",
          value: [{ id: 1, title: "Wrong chat", status: "in-progress" }],
        },
      }));

      const rejection = await collector.next();
      expect(rejection.type).toBe("error");
      expect(rejection.payload.code).toBe("SESSION_SCOPE_MISMATCH");
      expect(onUIStateUpdate).not.toHaveBeenCalled();
      ws.close();
    });

    it("authorizes session subscriptions before binding client state", async () => {
      const token = await createToken("session-owner");
      plane.canAccessSession = (sessionId, userId) => (
        sessionId === "owned-session" && userId === "session-owner"
      );

      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next();
      await new Promise((resolve) => setTimeout(resolve, 100));

      ws.send(JSON.stringify({ type: "subscribe", sessionId: "other-session" }));
      const rejection = await collector.next();
      expect(rejection.type).toBe("error");
      expect(rejection.payload.code).toBe("SESSION_FORBIDDEN");

      ws.send(JSON.stringify({ type: "subscribe", sessionId: "owned-session" }));
      const subscribed = await collector.next();
      expect(subscribed.type).toBe("session.created");
      expect(subscribed.sessionId).toBe("owned-session");
      expect(subscribed.payload.subscribed).toBe(true);
      ws.close();
    });

    it("stops session broadcasts immediately when access is revoked", async () => {
      const token = await createToken("revoked-owner");
      let allowed = true;
      plane.canAccessSession = () => allowed;
      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next();
      await new Promise((resolve) => setTimeout(resolve, 100));
      ws.send(JSON.stringify({ type: "subscribe", sessionId: "revoked-session" }));
      await collector.next();
      const event = { type: "session.updated", sessionId: "revoked-session", timestamp: new Date().toISOString(), payload: {} } as never;
      plane.broadcast("revoked-session", event);
      expect((await collector.next()).type).toBe("session.updated");
      allowed = false;
      plane.broadcast("revoked-session", event);
      plane.broadcastExcluding("revoked-session", "another-client", event);
      expect(await collector.maybeNext(200)).toBeNull();
      ws.close();
    });

    it("replays terminal buffer on subscription and only streams to subscribed clients", async () => {
      const token = await createToken("user-terminal-sync");
      plane.onTerminalReplay = (terminalId) => (terminalId === "term-sync" ? "buffered prompt>" : null);

      const subscribed = openWs(port, { token });
      await waitForOpen(subscribed.ws);
      await subscribed.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      subscribed.ws.send(JSON.stringify({ type: "subscribe", sessionId: "term-session", deviceId: "term-a" }));
      await subscribed.collector.next();

      const observer = openWs(port, { token });
      await waitForOpen(observer.ws);
      await observer.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      observer.ws.send(JSON.stringify({ type: "subscribe", sessionId: "term-session", deviceId: "term-b" }));
      await observer.collector.next();

      subscribed.ws.send(JSON.stringify({ type: "terminal.subscribe", terminalId: "term-sync" }));
      const ack = await subscribed.collector.next();
      expect(ack.type).toBe("surface.connected");
      expect(ack.payload.subscribed).toBe(true);
      const replay = await subscribed.collector.next();
      expect(replay.payload.data).toContain("buffered prompt>");
      expect(replay.payload.streamId).toBe("terminal:term-sync");
      expect(replay.payload.seq).toBe(0);
      expect(replay.payload.replay).toBe(true);

      plane.broadcastTerminalOutput("term-sync", "live output line", 7);

      const streamed = await subscribed.collector.next();
      expect(streamed.payload.data).toContain("live output line");
      expect(streamed.payload.streamId).toBe("terminal:term-sync");
      expect(streamed.payload.seq).toBe(1);
      expect(streamed.payload.outputOffset).toBe(7);

      plane.broadcastTerminalExit("term-sync", 0);
      expect((await subscribed.collector.next()).payload).toMatchObject({
        type: "terminal.exit", terminalId: "term-sync", exitCode: 0,
      });

      const noStream = await observer.collector.maybeNext(500);
      expect(noStream).toBeNull();

      plane.isTerminalClosed = (terminalId) => terminalId === "term-sync";
      observer.ws.send(JSON.stringify({ type: "terminal.subscribe", terminalId: "term-sync" }));
      expect((await observer.collector.next()).payload).toMatchObject({ subscribed: true });
      expect((await observer.collector.next()).payload).toMatchObject({ type: "terminal.output", replay: true });
      expect((await observer.collector.next()).payload).toMatchObject({ type: "terminal.exit", terminalId: "term-sync" });

      subscribed.ws.close();
      observer.ws.close();
    });

    it("replays only terminal output produced after the requested command offset", async () => {
      const token = await createToken("user-terminal-command-slice");
      plane.onTerminalReplay = ((terminalId: string, outputOffset?: number, outputEndOffset?: number) => {
        if (terminalId !== "term-command-slice") return null;
        return outputOffset === 2 && outputEndOffset === 4
          ? "current command output"
          : "older command output\ncurrent command output\nlater command output";
      }) as typeof plane.onTerminalReplay;

      const subscribed = openWs(port, { token });
      await waitForOpen(subscribed.ws);
      await subscribed.collector.next();
      await new Promise((resolve) => setTimeout(resolve, 100));
      subscribed.ws.send(JSON.stringify({ type: "subscribe", sessionId: "term-command-session" }));
      await subscribed.collector.next();

      subscribed.ws.send(JSON.stringify({
        type: "terminal.subscribe",
        terminalId: "term-command-slice",
        outputOffset: 2,
        outputEndOffset: 4,
      }));
      await subscribed.collector.next();
      const replay = await subscribed.collector.next();

      expect(replay.payload.data).toBe("current command output");
      expect(replay.payload.outputOffset).toBe(4);
      subscribed.ws.close();
    });

    it("returns only authenticated device ids from connected clients", async () => {
      const token = await createToken("user-devices");

      const authed = openWs(port, { token });
      await waitForOpen(authed.ws);
      await authed.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      authed.ws.send(JSON.stringify({ type: "subscribe", sessionId: "devices", deviceId: "device-auth" }));
      await authed.collector.next();

      const unauth = openWs(port);
      await waitForOpen(unauth.ws);
      await unauth.collector.next();
      unauth.ws.send(JSON.stringify({ type: "subscribe", sessionId: "devices", deviceId: "device-unauth" }));
      await unauth.collector.next();

      expect(plane.getConnectedDeviceIds()).toEqual(["device-auth"]);

      authed.ws.close();
      unauth.ws.close();
    });

    it("increments terminal stream sequence numbers across output events", async () => {
      const token = await createToken("user-terminal-seq");

      const subscribed = openWs(port, { token });
      await waitForOpen(subscribed.ws);
      await subscribed.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      subscribed.ws.send(JSON.stringify({ type: "subscribe", sessionId: "term-seq-session", deviceId: "term-seq-device" }));
      await subscribed.collector.next();

      subscribed.ws.send(JSON.stringify({ type: "terminal.subscribe", terminalId: "term-seq" }));
      await subscribed.collector.next();

      plane.broadcastTerminalOutput("term-seq", "first");
      plane.broadcastTerminalOutput("term-seq", "second");

      const first = await subscribed.collector.next();
      const second = await subscribed.collector.next();

      expect(first.payload.streamId).toBe("terminal:term-seq");
      expect(first.payload.seq).toBe(1);
      expect(second.payload.streamId).toBe("terminal:term-seq");
      expect(second.payload.seq).toBe(2);

      subscribed.ws.close();
    });

    it("orders remote provider events per session", async () => {
      const token = await createToken("user-provider-stream");
      const received: Array<{ sessionId: string; event: unknown; metadata?: { streamId: string; seq: number } }> = [];
      plane.onRemoteProviderEvent = (sessionId, event, metadata) => {
        received.push({ sessionId, event, metadata });
      };

      const remote = openWs(port, { token });
      await waitForOpen(remote.ws);
      await remote.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      remote.ws.send(JSON.stringify({
        type: "provider.event",
        payload: { sessionId: "provider-session-1", event: { type: "turn.started", sessionId: "provider-session-1" } },
      }));
      remote.ws.send(JSON.stringify({
        type: "provider.event",
        payload: { sessionId: "provider-session-1", event: { type: "turn.completed", sessionId: "provider-session-1" } },
      }));

      await new Promise((r) => setTimeout(r, 100));

      expect(received).toHaveLength(2);
      expect(received[0]?.metadata).toEqual({ streamId: "provider:provider-session-1", seq: 1 });
      expect(received[1]?.metadata).toEqual({ streamId: "provider:provider-session-1", seq: 2 });

      remote.ws.close();
    });

    it("routes resource work only to the owner's Windows node with terminal permission", async () => {
      const userId = "resource-worker-owner";
      const nodeId = "resource-worker-pc";
      const remote = openWs(port, { token: await createToken(userId) });
      try {
        await waitForOpen(remote.ws);
        await remote.collector.next();
        remote.ws.send(JSON.stringify({ type: "node.hello", payload: {
          id: nodeId, name: "Worker PC", role: "desktop", platform: "windows",
          capabilities: { tools: ["resource.worker", "resource.worker.sharing"] },
        } }));
        remote.ws.send(JSON.stringify({ type: "fs.register-node", payload: { id: nodeId, name: "Worker PC", platform: "windows" } }));
        await vi.waitFor(() => expect(plane.listResourceWorkers(userId)).toEqual([
          { id: nodeId, name: "Worker PC", sharing: true, terminalGranted: false },
        ]));
        expect(plane.listResourceWorkers("another-user")).toEqual([]);
        await expect(plane.proxyToolOp(nodeId, "resource.worker", { action: "start" }, { userId })).rejects.toThrow("permission_denied");
        await expect(plane.proxyToolOp(nodeId, "resource.worker", { action: "status" }, { userId: "another-user" })).rejects.toThrow("unavailable");
        await grantPermissions(remote, nodeId, { terminal: true });
        const result = plane.proxyToolOp(nodeId, "resource.worker", { action: "start" }, { userId, sessionId: "worker-chat" });
        let event = await remote.collector.next();
        while (event.type !== "tool.op-request") event = await remote.collector.next();
        expect(event.payload).toMatchObject({ tool: "resource.worker", sessionId: "worker-chat" });
        remote.ws.send(JSON.stringify({ type: "tool.op-response", payload: {
          requestId: event.payload.requestId, error: "The owner is using this PC. Resource sharing is off.",
        } }));
        await expect(result).rejects.toThrow("Resource sharing is off");
      } finally {
        remote.ws.close();
      }
    });

    it("orders remote tool output chunks per request", async () => {
      const token = await createToken("user-tool-stream");

      const remote = openWs(port, { token });
      await waitForOpen(remote.ws);
      await remote.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      remote.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: "remote-tool-node", name: "Remote Tool Node", platform: "linux", providers: [] },
      }));
      await new Promise((r) => setTimeout(r, 50));

      await grantPermissions(remote, "remote-tool-node", { terminal: true });

      const chunks: Array<{ chunk: string; metadata?: { streamId: string; seq: number } }> = [];
      const resultPromise = plane.proxyToolOp<{ ok: boolean }>(
        "remote-tool-node",
        "terminal.exec",
        { command: "echo hi" },
        {
          sessionId: "tool-stream-session",
          projectRoot: "/tmp",
          onOutputChunk: (chunk, metadata) => {
            chunks.push({ chunk, metadata });
          },
        },
      );

      const nodeRegistered = await remote.collector.next();
      expect(nodeRegistered.type).toBe("fs.node-registered");
      let request = await remote.collector.next();
      while (request.type === "node.updated") {
        request = await remote.collector.next();
      }
      expect(request.type).toBe("tool.op-request");
      const requestId = request.payload.requestId as string;

      remote.ws.send(JSON.stringify({
        type: "tool.op-output",
        payload: { requestId, chunk: "first\n" },
      }));
      remote.ws.send(JSON.stringify({
        type: "tool.op-output",
        payload: { requestId, chunk: "second\n" },
      }));
      remote.ws.send(JSON.stringify({
        type: "tool.op-response",
        payload: { requestId, result: { ok: true } },
      }));

      await expect(resultPromise).resolves.toEqual({ ok: true });
      expect(chunks).toEqual([
        { chunk: "first\n", metadata: { streamId: `tool:${requestId}`, seq: 1 } },
        { chunk: "second\n", metadata: { streamId: `tool:${requestId}`, seq: 2 } },
      ]);

      remote.ws.close();
    });

    it("proxies remote interactive terminal operations and forwards output", async () => {
      const token = await createToken("user-terminal-stream");

      const remote = openWs(port, { token });
      await waitForOpen(remote.ws);
      await remote.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      remote.ws.send(JSON.stringify({
        type: "node.hello",
        payload: {
          id: "remote-terminal-node",
          name: "Remote Terminal Node",
          platform: "linux",
          role: "desktop",
          capabilities: { providers: [], surfaces: ["filesystem", "terminal"], tools: [], interactiveTerminal: true },
        },
      }));
      remote.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: "remote-terminal-node", name: "Remote Terminal Node", platform: "linux", providers: [] },
      }));
      await new Promise((r) => setTimeout(r, 50));

      await grantPermissions(remote, "remote-terminal-node", { terminal: true });

      const outputEvents: Array<{ terminalId: string; data: string; nodeId?: string }> = [];
      plane.onRemoteTerminalOutput = (terminalId, data, nodeId) => {
        outputEvents.push({ terminalId, data, nodeId });
      };

      const resultPromise = plane.proxyTerminalOp<{ ok: boolean; pid: number; shell: string }>(
        "remote-terminal-node",
        "start",
        { terminalId: "term-remote", sessionId: "terminal-session", projectRoot: "/tmp", cols: 80, rows: 24 },
      );

      let request = await remote.collector.next();
      while (request.type !== "terminal.op-request") {
        expect(["node.updated", "fs.node-registered", "nodes.permissions"]).toContain(request.type);
        request = await remote.collector.next();
      }
      expect(request.type).toBe("terminal.op-request");
      expect(request.payload).toMatchObject({
        op: "start",
        terminalId: "term-remote",
        sessionId: "terminal-session",
        projectRoot: "/tmp",
        cols: 80,
        rows: 24,
      });
      const requestId = request.payload.requestId as string;

      remote.ws.send(JSON.stringify({
        type: "terminal.output",
        payload: { terminalId: "term-remote", data: "ready\\n" },
      }));
      remote.ws.send(JSON.stringify({
        type: "terminal.op-response",
        payload: { requestId, result: { ok: true, pid: 42, shell: "/bin/bash" } },
      }));

      await expect(resultPromise).resolves.toEqual({ ok: true, pid: 42, shell: "/bin/bash" });
      expect(outputEvents).toEqual([
        { terminalId: "term-remote", data: "ready\\n", nodeId: "remote-terminal-node" },
      ]);

      plane.sendTerminalOp("remote-terminal-node", "input", { terminalId: "term-remote", data: "pwd\\r" });
      request = await remote.collector.next();
      expect(request.type).toBe("terminal.op-request");
      expect(request.payload).toMatchObject({ op: "input", terminalId: "term-remote", data: "pwd\\r" });
      expect(request.payload.requestId).toBeUndefined();

      remote.ws.close();
    });

    it("denies terminal ops by default on an unconfigured node (deny-all) and records to audit", async () => {
      const token = await createToken("user-terminal-deny");

      const remote = openWs(port, { token });
      await waitForOpen(remote.ws);
      await remote.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      remote.ws.send(JSON.stringify({
        type: "node.hello",
        payload: {
          id: "deny-node",
          name: "Deny Node",
          platform: "linux",
          role: "desktop",
          capabilities: { providers: [], surfaces: ["filesystem", "terminal"], tools: [], interactiveTerminal: true },
        },
      }));
      remote.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: "deny-node", name: "Deny Node", platform: "linux", providers: [] },
      }));
      await new Promise((r) => setTimeout(r, 50));

      // No grants were configured — terminal must be rejected, not dispatched.
      await expect(
        plane.proxyTerminalOp("deny-node", "start", { cols: 80, rows: 24 }),
      ).rejects.toThrow(/permission_denied: node deny-node not granted terminal/);

      // No terminal.op-request was ever forwarded to the node (skip unrelated broadcasts).
      const forwarded = await remote.collector.maybeNext(150);
      expect(forwarded && forwarded.type).not.toBe("terminal.op-request");

      remote.ws.close();
    });

    it("denies agent-execution provider ops (CLI agent w/ full device access) by default", async () => {
      const token = await createToken("user-provider-deny");

      const remote = openWs(port, { token });
      await waitForOpen(remote.ws);
      await remote.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      remote.ws.send(JSON.stringify({
        type: "node.hello",
        payload: {
          id: "agent-deny-node",
          name: "Agent Deny Node",
          platform: "win32",
          role: "desktop",
          capabilities: { providers: ["cli"], surfaces: [], tools: [], interactiveTerminal: false },
        },
      }));
      remote.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: "agent-deny-node", name: "Agent Deny Node", platform: "win32", providers: ["cli"] },
      }));
      await new Promise((r) => setTimeout(r, 50));

      // No grants were configured — starting a CLI agent session on this node
      // (which would give full device access) must be rejected, not dispatched.
      await expect(
        plane.proxyProviderOp("agent-deny-node", "start-session", {
          provider: "cli",
          model: "gpt-4o",
          projectRoot: "C:\\\\Users\\\\me\\\\proj",
        }),
      ).rejects.toThrow(/permission_denied: node agent-deny-node not granted agent/);

      // send-turn and stop-session are gated too.
      await expect(
        plane.proxyProviderOp("agent-deny-node", "send-turn", { sessionId: "s1", message: "hi" }),
      ).rejects.toThrow(/not granted agent/);
      await expect(
        plane.proxyProviderOp("agent-deny-node", "stop-session", { sessionId: "s1" }),
      ).rejects.toThrow(/not granted agent/);
      await expect(
        plane.proxyProviderOp("agent-deny-node", "update", { providerId: "codex", providerType: "codex" }),
      ).rejects.toThrow(/not granted agent/);

      // No provider.op-request was ever forwarded to the node.
      const forwarded = await remote.collector.maybeNext(150);
      expect(forwarded && forwarded.type).not.toBe("provider.op-request");

      remote.ws.close();
    });

    it("authorizes paired node updates and accepts responses only from the dispatched connection", async () => {
      const token = await createToken("update-owner");
      const admin = openWs(port, { token });
      const remote = openWs(port, { token });
      await Promise.all([waitForOpen(admin.ws), waitForOpen(remote.ws)]);
      await Promise.all([admin.collector.next(), remote.collector.next()]);
      remote.ws.send(JSON.stringify({ type: "node.hello", payload: {
        id: "update-node", name: "Update node", platform: "linux", role: "remote",
        pairCredential: true, appVersion: "1.0.0", capabilities: { gatewayUpdate: true },
      } }));
      let message: any;
      do { message = await remote.collector.next(); } while (message.type !== "node.credential");
      expect(message.payload.credential).toMatch(/^jait-node-/);
      await expect(plane.proxyNodeUpdate("update-node", "other-user", "1.0.1")).rejects.toThrow(/unavailable/);
      await expect(plane.proxyNodeUpdate("update-node", "update-owner", "1.0.1")).rejects.toThrow(/not granted update/);
      await grantPermissions(admin, "update-node", { update: true });
      let settled = false;
      const pending = plane.proxyNodeUpdate("update-node", "update-owner", "1.0.1").then(result => { settled = true; return result; });
      do { message = await remote.collector.next(); } while (message.type !== "node.update-request");
      expect(message.payload.version).toBe("1.0.1");
      const requestId = message.payload.requestId;
      admin.ws.send(JSON.stringify({ type: "node.update-response", payload: { requestId, result: { ok: true, newVersion: "9.9.9" } } }));
      await new Promise(resolve => setTimeout(resolve, 50));
      expect(settled).toBe(false);
      remote.ws.send(JSON.stringify({ type: "node.update-response", payload: { requestId, result: { ok: true, newVersion: "1.0.1" } } }));
      await expect(pending).resolves.toEqual({ ok: true, newVersion: "1.0.1" });
      const disconnected = plane.proxyNodeUpdate("update-node", "update-owner", "1.0.2");
      const rejected = expect(disconnected).rejects.toThrow(/disconnected/i);
      do { message = await remote.collector.next(); } while (message.type !== "node.update-request");
      remote.ws.close();
      await rejected;
      admin.ws.close();
    });

    it("round-trips node grants through nodes.list and nodes.update-permissions", async () => {
      const token = await createToken("user-terminal-perms");

      const admin = openWs(port, { token });
      await waitForOpen(admin.ws);
      await admin.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      admin.ws.send(JSON.stringify({
        type: "node.hello",
        payload: {
          id: "roundtrip-node",
          name: "Roundtrip Node",
          platform: "darwin",
          role: "desktop",
          capabilities: { providers: [], surfaces: ["filesystem", "terminal"], tools: [], interactiveTerminal: true },
        },
      }));
      admin.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: "roundtrip-node", name: "Roundtrip Node", platform: "darwin", providers: [] },
      }));
      await new Promise((r) => setTimeout(r, 50));

      // Initially deny-all.
      admin.ws.send(JSON.stringify({ type: "nodes.list" }));
      let snap = await nextNodesPermissions(admin);
      let node = snap.payload.nodes.find((n: any) => n.id === "roundtrip-node");
      expect(node.permissions.terminal).toBe(false);
      expect(node.permissions.filesystem).toBe(false);

      // Grant terminal + filesystem.
      admin.ws.send(JSON.stringify({
        type: "nodes.update-permissions",
        payload: { nodeId: "roundtrip-node", grants: { terminal: true, filesystem: true } },
      }));
      // Broadcast arrives after the update is applied. Skip stale queued
      // snapshots (the nodes.list response) until we see the persisted grants.
      for (;;) {
        snap = await nextNodesPermissions(admin);
        node = snap.payload.nodes.find((n: any) => n.id === "roundtrip-node");
        if (node?.permissions?.terminal) break;
      }
      expect(node.permissions.terminal).toBe(true);
      expect(node.permissions.filesystem).toBe(true);
      expect(node.permissions.screen).toBe(false);

      admin.ws.close();
    });

    it("refuses to forget a connected node and removes it after disconnect", async () => {
      const token = await createToken("user-forget-node");
      const nodeClient = openWs(port, { token });
      await waitForOpen(nodeClient.ws);
      await nodeClient.collector.next();
      const admin = openWs(port, { token });
      await waitForOpen(admin.ws);
      await admin.collector.next();

      nodeClient.ws.send(JSON.stringify({
        type: "node.hello",
        payload: { id: "forget-node", name: "Forget Node", platform: "android", role: "remote" },
      }));
      await new Promise((r) => setTimeout(r, 50));
      admin.ws.send(JSON.stringify({ type: "nodes.forget", payload: { nodeId: "forget-node", requestId: "forget-online" } }));
      let onlineError: any;
      for (;;) {
        onlineError = await admin.collector.next();
        if (onlineError.type === "error") break;
      }
      expect(onlineError.payload).toMatchObject({ code: "NODE_ONLINE", requestId: "forget-online" });

      nodeClient.ws.close();
      await new Promise((r) => setTimeout(r, 50));
      admin.ws.send(JSON.stringify({ type: "nodes.forget", payload: { nodeId: "forget-node", requestId: "forget-offline" } }));
      for (;;) {
        const snapshot = await nextNodesPermissions(admin);
        if (!snapshot.payload.nodes.some((node: any) => node.id === "forget-node")) break;
      }
      let saved;
      do { saved = await admin.collector.next(); } while (saved.type !== "nodes.permissions.saved");
      expect(saved.payload).toEqual({ requestId: "forget-offline" });
      admin.ws.close();
    });

    it("accepts nodes.update-permissions with nodeId/grants at the message top level (web legacy shape)", async () => {
      const token = await createToken("user-top-level-perms");

      const client = openWs(port, { token });
      await waitForOpen(client.ws);
      await client.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      client.ws.send(JSON.stringify({
        type: "node.hello",
        payload: {
          id: "top-level-node",
          name: "Top Level Node",
          platform: "darwin",
          role: "desktop",
          capabilities: { providers: [], surfaces: ["filesystem", "terminal"], tools: [], interactiveTerminal: true },
        },
      }));
      client.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: "top-level-node", name: "Top Level Node", platform: "darwin", providers: [] },
      }));
      await new Promise((r) => setTimeout(r, 50));

      // The web hook historically sent nodeId/grants at the TOP level (not nested
      // in `payload`). The handler must accept that shape too.
      client.ws.send(JSON.stringify({
        type: "nodes.update-permissions",
        nodeId: "top-level-node",
        grants: { terminal: true, filesystem: true },
      }));

      // Verify via the nodes.permissions broadcast that the grants were applied.
      let snap: any;
      for (;;) {
        snap = await nextNodesPermissions(client);
        const node = snap.payload.nodes.find((n: any) => n.id === "top-level-node");
        if (node?.permissions?.terminal) break;
      }
      const applied = snap.payload.nodes.find((n: any) => n.id === "top-level-node");
      expect(applied.permissions.terminal).toBe(true);
      expect(applied.permissions.filesystem).toBe(true);
      expect(applied.permissions.screen).toBe(false);

      // No BAD_REQUEST was emitted for this message.
      const err = await client.collector.maybeNext(150);
      expect(err && err.type).not.toBe("error");

      client.ws.close();
    });

    it("fast-fails terminal.start on nodes that do not claim interactiveTerminal support", async () => {
      const token = await createToken("user-terminal-nocap");

      const remote = openWs(port, { token });
      await waitForOpen(remote.ws);
      await remote.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      // Advertise a "terminal" surface but NOT interactiveTerminal — simulates
      // an older desktop build that ignores terminal.op-request.
      remote.ws.send(JSON.stringify({
        type: "node.hello",
        payload: {
          id: "remote-terminal-legacy",
          name: "Legacy Terminal Node",
          platform: "linux",
          role: "desktop",
          capabilities: { providers: [], surfaces: ["filesystem", "terminal"], tools: [] },
        },
      }));
      remote.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: "remote-terminal-legacy", name: "Legacy Terminal Node", platform: "linux", providers: [] },
      }));
      await new Promise((r) => setTimeout(r, 50));

      await grantPermissions(remote, "remote-terminal-legacy", { terminal: true });

      await expect(
        plane.proxyTerminalOp("remote-terminal-legacy", "start", {
          terminalId: "term-legacy",
          sessionId: "s",
          projectRoot: "/tmp",
        }),
      ).rejects.toThrow(/does not support interactive terminals/);

      remote.ws.close();
    });

    it("reconnects with same device id without creating duplicates", async () => {
      const token = await createToken("user-reconnect");

      const first = openWs(port, { token });
      await waitForOpen(first.ws);
      await first.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      first.ws.send(JSON.stringify({ type: "subscribe", sessionId: "reconnect", deviceId: "device-r1" }));
      await first.collector.next();
      expect(plane.getConnectedDeviceIds()).toEqual(["device-r1"]);

      first.ws.close();
      await new Promise((r) => setTimeout(r, 150));

      const second = openWs(port, { token });
      await waitForOpen(second.ws);
      await second.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      second.ws.send(JSON.stringify({ type: "subscribe", sessionId: "reconnect", deviceId: "device-r1" }));
      await second.collector.next();

      expect(plane.getConnectedDeviceIds()).toEqual(["device-r1"]);
      second.ws.close();
    });

    it("returns a surface registry snapshot for root:/surfaces subscriptions", async () => {
      const token = await createToken("user-surface-registry");
      plane.getSurfaceSnapshot = () => ({
        serverTime: new Date().toISOString(),
        surfaces: [
          {
            id: "surface-1",
            type: "terminal",
            state: "running",
            sessionId: "session-1",
            metadata: { projectRoot: "/tmp/project" },
          },
        ],
      });

      const client = openWs(port, { token });
      await waitForOpen(client.ws);
      await client.collector.next();
      await new Promise((r) => setTimeout(r, 100));

      client.ws.send(JSON.stringify({
        type: "resource.subscribe",
        payload: { resource: "root:/surfaces" },
      }));

      const registry = await client.collector.next();
      expect(registry.type).toBe("surface.registry");
      expect(Array.isArray(registry.payload.surfaces)).toBe(true);
      expect(registry.payload.surfaces).toHaveLength(1);
      expect(registry.payload.surfaces[0]?.id).toBe("surface-1");
      client.ws.close();
    });

    it("scopes terminal lifecycle events to terminal access even outside a chat subscription", async () => {
      plane.canAccessSession = () => false;
      plane.canAccessTerminal = (id, userId) => id === "terminal-1" && userId === "terminal-owner";
      const owner = openWs(port, { token: await createToken("terminal-owner") });
      const other = openWs(port, { token: await createToken("another-user") });
      await Promise.all([waitForOpen(owner.ws), waitForOpen(other.ws)]);
      await Promise.all([owner.collector.next(), other.collector.next()]);

      const surface = { id: "terminal-1", type: "terminal" };
      const event = { sessionId: "", timestamp: new Date().toISOString(), payload: { surface } };
      plane.broadcastAll({ ...event, type: "surface.updated" }, surface.id);
      plane.broadcastTerminalExecution("worker-session", "terminal-owner", { terminalId: surface.id, execution: null });
      plane.broadcastAll({ ...event, type: "surface.disconnected" }, surface.id);

      expect((await owner.collector.next()).type).toBe("surface.updated");
      expect((await owner.collector.next()).type).toBe("terminal.execution");
      expect((await owner.collector.next()).type).toBe("surface.disconnected");
      expect(await other.collector.maybeNext(100)).toBeNull();
      owner.ws.close();
      other.ws.close();
    });

    it("returns pending approval IDs only for accessible sessions and clears on reconnect", async () => {
      const token = await createToken("approval-owner");
      plane.canAccessSession = (sessionId, userId) => sessionId === "owned" && userId === "approval-owner";
      plane.getPendingConsents = () => [{ id: "request-1", sessionId: "owned" }, { id: "private", sessionId: "other-user" }];
      const client = openWs(port, { token });
      await waitForOpen(client.ws);
      await client.collector.next();
      await new Promise((resolve) => setTimeout(resolve, 100));
      const subscribe = () => client.ws.send(JSON.stringify({ type: "resource.subscribe", payload: { resource: "root:/pending-consents" } }));
      subscribe();
      const snapshot = await client.collector.next();
      expect(snapshot.type).toBe("consent.pending-snapshot");
      expect(snapshot.payload).toEqual({ requests: [{ id: "request-1", sessionId: "owned" }] });
      plane.getPendingConsents = () => [];
      subscribe();
      expect((await client.collector.next()).payload).toEqual({ requests: [] });
      client.ws.close();
    });

    it("returns the authoritative streaming-session snapshot after reconnect", async () => {      const token = await createToken("user-streaming-sessions");
      plane.getStreamingSessionIds = (userId) => (
        userId === "user-streaming-sessions" ? [] : ["wrong-user-session"]
      );

      const client = openWs(port, { token });
      await waitForOpen(client.ws);
      await client.collector.next();
      await new Promise((resolve) => setTimeout(resolve, 100));

      client.ws.send(JSON.stringify({
        type: "resource.subscribe",
        payload: { resource: "root:/streaming-sessions" },
      }));

      const snapshot = await client.collector.next();
      expect(snapshot.type).toBe("session.streaming-snapshot");
      expect(snapshot.payload).toEqual({ sessionIds: [] });
      client.ws.close();
    });

    it("handles subscribe/auth race: rejects before auth and accepts after authenticate", async () => {
      const token = await createToken("user-auth-race");
      const client = openWs(port);
      await waitForOpen(client.ws);
      await client.collector.next();

      client.ws.send(JSON.stringify({ type: "subscribe", sessionId: "race-session", deviceId: "race-device" }));
      const unauthorized = await client.collector.next();
      expect(unauthorized.type).toBe("error");
      expect(unauthorized.payload.code).toBe("UNAUTHORIZED");

      client.ws.send(JSON.stringify({ type: "authenticate", token }));
      const authenticated = await client.collector.next();
      expect(authenticated.type).toBe("session.created");
      expect(authenticated.payload.authenticated).toBe(true);

      client.ws.send(JSON.stringify({ type: "subscribe", sessionId: "race-session", deviceId: "race-device" }));
      const subscribed = await client.collector.next();
      expect(subscribed.type).toBe("session.created");
      expect(subscribed.payload.subscribed).toBe(true);

      client.ws.close();
    });
  });




  describe("remote background commands", () => {
    /** Register a node and grant it terminal access. */
    async function connectNode(user: string, nodeId: string) {
      const token = await createToken(user);
      const remote = openWs(port, { token });
      await waitForOpen(remote.ws);
      await remote.collector.next();
      await new Promise((r) => setTimeout(r, 100));
      remote.ws.send(JSON.stringify({
        type: "fs.register-node",
        payload: { id: nodeId, name: nodeId, platform: "linux", providers: [] },
      }));
      await new Promise((r) => setTimeout(r, 50));
      await grantPermissions(remote, nodeId, { terminal: true });
      return remote;
    }

    it("routes a node-reported completion to the session that started it", async () => {
      const remote = await connectNode("user-bg-ok", "bg-node");
      const completions: BackgroundCommandResult[] = [];
      const unregister = backgroundCommandMonitor.setCompletionHandler((r) => {
        completions.push(r);
      });

      try {
        const backgroundId = plane.registerRemoteBackgroundCommand({
          nodeId: "bg-node",
          sessionId: "chat-session-1",
          command: "npm test",
        });

        remote.ws.send(JSON.stringify({
          type: "tool.background-complete",
          payload: { backgroundId, exitCode: 1, output: "3 failing" },
        }));
        await new Promise((r) => setTimeout(r, 100));

        expect(completions).toHaveLength(1);
        // The session comes from the gateway's own registration, never the node.
        expect(completions[0]).toMatchObject({
          sessionId: "chat-session-1",
          command: "npm test",
          exitCode: 1,
          output: "3 failing",
        });
      } finally {
        unregister();
        remote.ws.close();
      }
    });

    it("ignores completions for unknown or already-completed ids", async () => {
      const remote = await connectNode("user-bg-unknown", "bg-node-2");
      const completions: BackgroundCommandResult[] = [];
      const unregister = backgroundCommandMonitor.setCompletionHandler((r) => {
        completions.push(r);
      });

      try {
        const backgroundId = plane.registerRemoteBackgroundCommand({
          nodeId: "bg-node-2",
          sessionId: "chat-session-2",
          command: "npm test",
        });

        remote.ws.send(JSON.stringify({
          type: "tool.background-complete",
          payload: { backgroundId: "never-registered", exitCode: 0, output: "x" },
        }));
        // A replayed completion must not fire the handler twice.
        remote.ws.send(JSON.stringify({
          type: "tool.background-complete",
          payload: { backgroundId, exitCode: 0, output: "done" },
        }));
        remote.ws.send(JSON.stringify({
          type: "tool.background-complete",
          payload: { backgroundId, exitCode: 0, output: "done again" },
        }));
        await new Promise((r) => setTimeout(r, 100));

        expect(completions).toHaveLength(1);
        expect(completions[0]?.output).toBe("done");
      } finally {
        unregister();
        remote.ws.close();
      }
    });

    it("ignores a completion sent by a different node", async () => {
      const owner = await connectNode("user-bg-owner", "bg-owner");
      const intruder = await connectNode("user-bg-intruder", "bg-intruder");
      const completions: BackgroundCommandResult[] = [];
      const unregister = backgroundCommandMonitor.setCompletionHandler((r) => {
        completions.push(r);
      });

      try {
        const backgroundId = plane.registerRemoteBackgroundCommand({
          nodeId: "bg-owner",
          sessionId: "chat-session-3",
          command: "deploy",
        });

        intruder.ws.send(JSON.stringify({
          type: "tool.background-complete",
          payload: { backgroundId, exitCode: 0, output: "spoofed" },
        }));
        await new Promise((r) => setTimeout(r, 100));

        expect(completions).toHaveLength(0);
      } finally {
        unregister();
        owner.ws.close();
        intruder.ws.close();
      }
    });

    it("drops pending completions when the node disconnects", async () => {
      const remote = await connectNode("user-bg-drop", "bg-node-3");
      const completions: BackgroundCommandResult[] = [];
      const unregister = backgroundCommandMonitor.setCompletionHandler((r) => {
        completions.push(r);
      });

      try {
        plane.registerRemoteBackgroundCommand({
          nodeId: "bg-node-3",
          sessionId: "chat-session-4",
          command: "npm test",
        });

        remote.ws.close();
        await new Promise((r) => setTimeout(r, 150));

        expect(completions).toHaveLength(0);
        expect((plane as any).remoteBackgroundCommands.size).toBe(0);
      } finally {
        unregister();
      }
    });
  });

  describe("error handling", () => {
    it("returns error for invalid JSON", async () => {
      const token = await createToken("user-err");
      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next();
      await new Promise((r) => setTimeout(r, 100));

      ws.send("not valid json{{{");
      const msg = await collector.next();
      expect(msg.type).toBe("error");
      expect(msg.payload.message).toBe("Invalid JSON");
      ws.close();
    });

    it("returns error for unknown message type", async () => {
      const token = await createToken("user-unk");
      const { ws, collector } = openWs(port, { token });
      await waitForOpen(ws);
      await collector.next();
      await new Promise((r) => setTimeout(r, 100));

      ws.send(JSON.stringify({ type: "nonexistent.action" }));
      const msg = await collector.next();
      expect(msg.type).toBe("error");
      expect(msg.payload.message).toContain("Unknown message type");
      ws.close();
    });
  });
});
