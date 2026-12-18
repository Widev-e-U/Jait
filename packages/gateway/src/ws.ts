import { WebSocketServer, type WebSocket } from "ws";
import { MessengerBridge } from "./services/messenger-bridge.js";
import { UserNotifications } from "./services/user-notifications.js";
import { ChatNotificationsService } from "./services/chat-notifications.js";
import type { MessengerToolResponse } from "@jait/shared";
import type { WsEvent, ChatNotificationState, NotificationContext, SessionWait, UserNotification } from "@jait/shared";
import type { UICommandPayload } from "@jait/shared";
import type {
  ScreenShareOffer,
  ScreenShareAnswer,
  ScreenShareIceCandidate,
  ScreenShareSessionState,
  DeviceRegistrationResult,
  FsNode,
  FsBrowseEntry,
  NodeHelloPayload,
  NodeRegistrySnapshot,
  NodeState,
  TerminalExecutionPayload,
} from "@jait/shared";
import type { AppConfig } from "./config.js";
import { nanoid } from "nanoid";
import * as jose from "jose";
import { NodeCredentialsService } from "./services/node-credentials.js";
import { isAllowedRequestOrigin } from "./security/request-origin.js";
import type { Server as HttpServer } from "node:http";
import { isAllowedDeviceName, NODE_PROTOCOL_VERSION, normalizeDeviceName } from "@jait/shared";
import { NodeStateManager } from "./services/node-state-manager.js";
import type { ToolOutputStreamMetadata } from "./tools/contracts.js";
import type { JaitDB } from "./db/connection.js";
import { NodePermissionsService, isNodeCapability } from "./services/node-permissions.js";
import { backgroundCommandMonitor } from "./services/background-command-monitor.js";
import type {
  NodeCapability,
  NodePlatform,
  NodeRole,
  NodeSurfaceType,
  NodeWithPermissions,
} from "@jait/shared";
import type { NodeCapabilities } from "@jait/shared";

/**
 * How long the gateway keeps a slot open for a node to report a background
 * command's completion. Mirrors the local monitor's window.
 */
const REMOTE_BACKGROUND_MAX_WATCH_MS = 6 * 60 * 60_000;

const EMPTY_CAPABILITIES: NodeCapabilities = {
  providers: [],
  surfaces: [],
  tools: [],
  screenShare: false,
  voice: false,
  preview: false,
};

/**
 * Which shell a client is running in. Reported by the client at connect time
 * (`?surface=`) and used to decide who raises an *OS-level* notification: a
 * browser tab and the Desktop app on the same machine are two clients but one
 * human, so only one of them should light up the system tray.
 */
export type ClientSurface = "desktop" | "web" | "mobile" | "unknown";

const CLIENT_SURFACES: readonly ClientSurface[] = ["desktop", "web", "mobile", "unknown"];

export function parseClientSurface(value: string | null | undefined): ClientSurface {
  return CLIENT_SURFACES.includes(value as ClientSurface) ? value as ClientSurface : "unknown";
}

interface ConnectedClient {
  id: string;
  ws: WebSocket;
  deviceId: string | null;
  sessionId: string | null;
  userId: string | null;
  surface: ClientSurface;
  authenticated: boolean;
  expiresAt?: number;
  pairedNodeId?: string;
  nodeCredential?: string;
  connectedAt: Date;
  /** Terminal IDs this client is subscribed to for output streaming */
  terminalSubscriptions: Set<string>;
}

/**
 * Provider ops that run the remote CLI agent on the node with full device
 * access. These are the session lifecycle ops proxied by RemoteCliProvider and
 * must be gated behind the "agent" capability. Auth/listing ops (auth-status,
 * list-models, etc.) do not execute the agent, so they stay ungated.
 */
function isAgentProviderOp(op: string): boolean {
  return op === "start-session" || op === "send-turn" || op === "stop-session" || op === "update";
}

export function nodeCapabilityForTool(
  tool: string,
  args: Record<string, unknown> = {},
): NodeCapability | undefined {
  if (tool === "computer.session") return args.action === "stop" ? undefined : "input";
  if (tool === "computer.observe") return "screen";
  if (tool === "resource.worker" && args.action === "start") return "terminal";
  if (tool.startsWith("computer.")) return "input";
  if (/^(terminal|shell|command)\./.test(tool)) return "terminal";
  if (/^(file|fs|read|write|search)\./.test(tool)) return "filesystem";
  if (/^(browser|web)\./.test(tool)) return "browser";
  if (tool.startsWith("screen")) return "screen";
  if (tool.startsWith("voice")) return "voice";
  if (tool.startsWith("camera")) return "camera";
  return undefined;
}

export function resolveSessionScopedClientTarget(
  subscribedSessionId: string | null,
  requestedSessionId: unknown,
): string | null {
  if (!subscribedSessionId) return null;
  if (
    typeof requestedSessionId === "string"
    && requestedSessionId.length > 0
    && requestedSessionId !== subscribedSessionId
  ) {
    return null;
  }
  return subscribedSessionId;
}

export class WsControlPlane {
  readonly messenger = new MessengerBridge();
  private chatNotifications: ChatNotificationsService;
  private userNotifications: UserNotifications;
  onUserNotification?: (userId: string, notification: UserNotification) => void;

  publishUserNotification(userId: string, notification: UserNotification): boolean {
    if (!this.userNotifications.publish(userId, notification)) return false;
    this.broadcastToUser(userId, {
      type: "notification", sessionId: "", timestamp: new Date().toISOString(), payload: notification,
    });
    this.onUserNotification?.(userId, notification);
    return true;
  }

  trackNotification(userId: string, id: string): boolean {
    this.userNotifications.track(userId, id);
    return !this.userNotifications.isRead(userId, id);
  }

  readNotification(userId: string, id: string, sessionId?: string): void {
    if (!sessionId) {
      if (!this.userNotifications.read(userId, id)) return;
      const state = { id, sessionId: "", replaceId: id, read: true };
      this.broadcastToUser(userId, {
        type: "notification.cleared", sessionId: "", timestamp: new Date().toISOString(), payload: state,
      });
      this.onChatNotificationRead?.(state, userId);
      return;
    }
    if (!this.canAccessSession?.(sessionId, userId)) return;
    const entry = this.chatNotifications.get(sessionId);
    if (!entry || entry.userId !== userId || entry.state.id !== id || entry.state.read) return;
    entry.state = { ...entry.state, read: true };
    this.chatNotifications.set(userId, entry.state);
    this.broadcastToUser(userId, {
      type: "notification.cleared", sessionId, timestamp: new Date().toISOString(), payload: entry.state,
    });
    this.onChatNotificationRead?.(entry.state, userId);
  }
  onChatNotificationRead?: (state: ChatNotificationState, userId: string) => void;

  publishChatNotification(userId: string, notification: { id: string; title: string; body: string } & NotificationContext) {
    if (!notification.sessionId) return;
    const sessionId = notification.sessionId;
    this.chatNotifications.set(userId, {
      id: notification.id, sessionId, replaceId: notification.replaceId ?? notification.id, read: false,
    });
    this.broadcastToUser(userId, {
      type: "notification", sessionId, timestamp: new Date().toISOString(), payload: notification,
    });
  }
  private wss: WebSocketServer | null = null;
  private clients = new Map<string, ConnectedClient>();
  private jwtSecret: Uint8Array;
  /** Server-side keepalive: pings clients and terminates dead sockets. */
  private heartbeatTimer: ReturnType<typeof setInterval> | null = null;
  /** Node capability grants — source of truth for route-boundary enforcement. */
  private nodePermissions!: NodePermissionsService;

  /** Filesystem nodes registered by clients (keyed by node ID) */
  private fsNodes = new Map<string, FsNode>();
  /** Pending fs browse requests waiting for a response from a remote node */
  private pendingFsBrowse = new Map<string, {
    resolve: (value: { path: string; parent: string | null; entries: FsBrowseEntry[] }) => void;
    reject: (reason: Error) => void;
    timer: ReturnType<typeof setTimeout>;
  }>();

  /** Generic pending fs operations (stat, read, write, list) waiting for remote node response */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private pendingFsOps = new Map<string, {
    resolve: (value: any) => void;
    reject: (reason: Error) => void;
    timer: ReturnType<typeof setTimeout>;
  }>();

  private pendingNodeUpdates = new Map<string, { clientId: string; resolve: (value: unknown) => void; reject: (reason: Error) => void; timer: ReturnType<typeof setTimeout> }>();

  /** Pending remote provider operation requests */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private pendingProviderOps = new Map<string, {
    resolve: (value: any) => void;
    reject: (reason: Error) => void;
    timer: ReturnType<typeof setTimeout>;
    clientId: string;
  }>();

  /** Pending remote tool execution requests */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private pendingToolOps = new Map<string, {
    clientId: string;
    resolve: (value: any) => void;
    reject: (reason: Error) => void;
    timer: ReturnType<typeof setTimeout>;
    onOutputChunk?: (chunk: string, metadata?: ToolOutputStreamMetadata) => void;
  }>();

  /** Pending remote interactive terminal operation requests */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private pendingTerminalOps = new Map<string, {
    resolve: (value: any) => void;
    reject: (reason: Error) => void;
    timer: ReturnType<typeof setTimeout>;
  }>();

  /**
   * Background commands running on remote nodes, awaiting a completion push.
   *
   * The gateway mints the id and remembers the session itself, so a node can
   * only ever complete a command the gateway actually dispatched to it — a
   * node-supplied session id is never trusted.
   */
  private remoteBackgroundCommands = new Map<string, {
    nodeId: string;
    sessionId: string;
    command: string;
    startedAt: number;
    timer: ReturnType<typeof setTimeout>;
  }>();
  readonly nodeCredentials: NodeCredentialsService;
  private nodeStates = new NodeStateManager();
  private terminalStreamState = new Map<string, { nextSeq: number; streamId: string }>();
  private providerStreamState = new Map<string, { nextSeq: number; streamId: string }>();
  private toolStreamState = new Map<string, { nextSeq: number; streamId: string }>();
  private pendingArchitectureRenders = new Map<string, {
    resolve: (value: { ok: true } | { ok: false; error: string }) => void;
    reject: (reason: Error) => void;
    timer: ReturnType<typeof setTimeout>;
  }>();
  getThreadSnapshot?: (userId: string) => { serverTime: string; threads: unknown[]; hasMore?: boolean };
  getPendingConsents?: () => Array<{ id: string; sessionId: string }>;
  /** Pending `user.ask` questions, so a reconnecting client can badge chats that still need an answer. */
  getPendingQuestions?: () => Array<{ id: string; sessionId: string }>;
  /**
   * Every outstanding "this chat is stopped, here is why" state, so a
   * reconnecting client can restore reason-aware chat icons (question, consent,
   * secret, browser takeover, interactive terminal, background command).
   */
  getSessionWaits?: () => SessionWait[];
  getAgentControlState?: (userId: string) => import("./services/agent-control.js").AgentControlState;
  getStreamingSessionIds?: (userId: string) => string[];
  getSurfaceSnapshot?: (userId?: string | null) => { serverTime: string; surfaces: unknown[] };
  getBrowserSnapshot?: (userId?: string | null) => { serverTime: string; sessions: unknown[]; interventions: unknown[] };

  constructor(private config: AppConfig, db?: JaitDB) {
    if (!config.jwtSecret.trim()) throw new Error("JWT secret is not configured");
    this.jwtSecret = new TextEncoder().encode(config.jwtSecret);
    this.chatNotifications = new ChatNotificationsService(db);
    this.userNotifications = new UserNotifications(db);
    this.nodePermissions = new NodePermissionsService(db ?? null);
    this.nodeCredentials = new NodeCredentialsService(db ?? null);
    this.canAccessNode = (id, userId) => Boolean(userId && (id === "gateway"
      ? this.isGatewayOwner?.(userId)
      : this.nodeCredentials.owner(id) === userId));
  }

  /**
   * Attach the WebSocket server to an existing HTTP server (shares port).
   * Falls back to standalone port if no httpServer is provided.
   */
  start(httpServer?: HttpServer) {
    if (httpServer) {
      this.wss = new WebSocketServer({
        noServer: true,
        verifyClient: ({ req }, done) => {
          if (isAllowedRequestOrigin(req.headers, this.config)) {
            done(true);
            return;
          }
          // The bundled Android WebView loads from https://localhost. Verify its
          // explicit account token before upgrading this cross-origin request.
          const url = new URL(req.url ?? "/", "http://localhost");
          const token = url.searchParams.get("token");
          if (req.headers.origin !== "https://localhost" || url.pathname !== "/"
              || url.searchParams.get("surface") !== "mobile" || !token) {
            done(false, 403);
            return;
          }
          void this.verifyAccountToken(token).then(() => done(true), () => done(false, 403));
        },
      });
      console.log("WebSocket control plane attached to HTTP server (shared port)");
      httpServer.on("upgrade", (req, socket, head) => {
        const url = new URL(req.url ?? "/", `http://${req.headers.host ?? "localhost"}`);
        if (url.pathname.startsWith("/api/live-view/") || url.pathname.startsWith("/preview/")) return;
        if (url.pathname.startsWith("/ws/voice-assistant")) return;
        this.wss?.handleUpgrade(req, socket, head, (ws) => {
          this.wss?.emit("connection", ws, req);
        });
      });
    } else {
      this.wss = new WebSocketServer({ port: this.config.wsPort });
      console.log(`WebSocket control plane listening on port ${this.config.wsPort}`);
    }

    // Server-side keepalive: every 30s ping every client. Clients that fail
    // to pong within the interval are dead (NAT timeout, crashed, etc.) and
    // get terminated so they unregister instead of ghosting as "online".
    this.heartbeatTimer = setInterval(() => {
      for (const client of this.clients.values()) {
        const ws = client.ws as WebSocket & { isAlive?: boolean };
        if (ws.isAlive === false) {
          ws.terminate();
          continue;
        }
        ws.isAlive = false;
        try { ws.ping(); } catch { /* socket already closing */ }
      }
    }, 30000);

    this.wss.on("connection", async (ws, req) => {
      (ws as WebSocket & { isAlive?: boolean }).isAlive = true;
      ws.on("pong", () => { (ws as WebSocket & { isAlive?: boolean }).isAlive = true; });
      const clientId = nanoid();
      const client: ConnectedClient = {
        id: clientId,
        ws,
        deviceId: null,
        sessionId: null,
        userId: null,
        surface: "unknown",
        authenticated: false,
        connectedAt: new Date(),
        terminalSubscriptions: new Set(),
      };
      this.clients.set(clientId, client);

      // Try to authenticate from query string token or Authorization header
      const url = new URL(req.url ?? "/", `http://${req.headers.host ?? "localhost"}`);
      client.surface = parseClientSurface(url.searchParams.get("surface"));
      const token = url.searchParams.get("token")
        ?? this.extractBearerToken(req.headers.authorization)
        ?? this.extractCookieToken(req.headers.cookie);

      if (token) {
        await this.authenticateClient(client, token);
      }

      this.send(ws, {
        type: "session.created",
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { clientId, authenticated: client.authenticated },
      });

      let messageQueue = Promise.resolve();
      ws.on("message", (raw) => {
        try {
          const msg = JSON.parse(raw.toString()) as {
            type: string;
            token?: string;
            sessionId?: string;
            deviceId?: string;
            payload?: unknown;
          };
          messageQueue = messageQueue.then(() => this.handleMessage(client, msg)).catch(() => {
            this.denyControl(client, "BAD_REQUEST");
          });
        } catch {
          this.send(ws, {
            type: "error",
            sessionId: client.sessionId ?? "",
            timestamp: new Date().toISOString(),
            payload: { message: "Invalid JSON" },
          });
        }
      });

      ws.on("close", () => {
        this.messenger.unregister(clientId);
        this.rejectPendingProviderOpsForClient(clientId);
        this.dropRemoteBackgroundCommandsForClient(clientId);
        this.broadcastDisconnectedNodes(clientId);
        this.clients.delete(clientId);
        this.broadcastFsNodeChange(clientId);
      });

      ws.on("error", () => {
        this.messenger.unregister(clientId);
        this.rejectPendingProviderOpsForClient(clientId);
        this.dropRemoteBackgroundCommandsForClient(clientId);
        this.broadcastDisconnectedNodes(clientId);
        this.clients.delete(clientId);
        this.broadcastFsNodeChange(clientId);
      });
    });
  }

  private extractBearerToken(header: string | undefined): string | null {
    if (!header?.startsWith("Bearer ")) return null;
    return header.slice(7);
  }

  private extractCookieToken(header: string | undefined): string | null {
    if (!header) return null;
    const match = header.split(";").map(c => c.trim()).find(c => c.startsWith("jait_token="));
    return match ? match.slice("jait_token=".length) : null;
  }

  private async verifyAccountToken(token: string): Promise<{ userId: string; expiresAt: number }> {
    const { payload } = await jose.jwtVerify(token, this.jwtSecret, { algorithms: ["HS256"] });
    if (typeof payload.sub !== "string" || !payload.sub || typeof payload.exp !== "number"
        || payload.purpose || (this.isValidUser && !this.isValidUser(payload.sub))) {
      throw new Error("Invalid account token");
    }
    return { userId: payload.sub, expiresAt: payload.exp * 1000 };
  }

  private async authenticateClient(client: ConnectedClient, token: string): Promise<boolean> {
    this.messenger.unregister(client.id);
    try {
      if (token.startsWith("jait-node-")) {
        const paired = this.nodeCredentials.resolve(token);
        if (!paired) throw new Error("Revoked node credential");
        client.authenticated = true;
        client.userId = paired.userId;
        client.pairedNodeId = paired.nodeId;
        client.nodeCredential = token;
        return true;
      }
      const { userId, expiresAt } = await this.verifyAccountToken(token);
      // Re-authentication may change identity: drop all prior subscriptions.
      client.terminalSubscriptions.clear();
      client.sessionId = null;
      client.deviceId = null;
      client.pairedNodeId = undefined;
      client.nodeCredential = undefined;
      client.authenticated = true;
      client.expiresAt = expiresAt;
      client.userId = userId;
      return true;
    } catch {
      client.authenticated = false;
      client.userId = null;
      client.sessionId = null;
      client.terminalSubscriptions.clear();
      this.send(client.ws, {
        type: "error",
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { message: "Authentication failed", code: "UNAUTHORIZED" },
      });
      client.ws.close(4001, "Unauthorized");
      return false;
    }
  }

  private async handleMessage(
    client: ConnectedClient,
    msg: { type: string; token?: string; sessionId?: string; deviceId?: string; payload?: unknown },
  ) {
    const isNodeMutation = msg.type === "nodes.update-permissions" || msg.type === "nodes.forget";
    const requestId = isNodeMutation ? (msg.payload as { requestId?: unknown } | undefined)?.requestId : undefined;
    const nodeRequestId = typeof requestId === "string" ? requestId : undefined;
    const sendNodeError = (code: string, message: string) => this.send(client.ws, {
      type: "error", sessionId: client.sessionId ?? "", timestamp: new Date().toISOString(),
      payload: { code, message, requestId: nodeRequestId },
    });
    const nodeSaved = () => {
      this.broadcastNodePermissions();
      if (nodeRequestId) this.send(client.ws, {
        type: "nodes.permissions.saved", sessionId: client.sessionId ?? "", timestamp: new Date().toISOString(),
        payload: { requestId: nodeRequestId },
      });
    };
    if (msg.type !== "authenticate" && !this.hasAuthority(client)) {
      this.denyControl(client, "UNAUTHORIZED", nodeRequestId);
      return;
    }
    if (["terminal.subscribe", "terminal.input", "terminal.resize"].includes(msg.type)) {
      const id = (msg as { terminalId?: string }).terminalId;
      if (!id || !this.canAccessTerminal?.(id, client.userId)) {
        this.denyControl(client, "TERMINAL_FORBIDDEN");
        return;
      }
    }
    if (["consent.approve", "consent.reject"].includes(msg.type)) {
      const id = (msg as { requestId?: string }).requestId;
      if (!id || !this.canAccessConsent?.(id, client.userId)) {
        this.denyControl(client, "CONSENT_FORBIDDEN");
        return;
      }
    }
    // A paired headless node can only identify itself and answer node operations.
    if (client.pairedNodeId && !new Set(["authenticate", "node.hello", "fs.register-node", "fs.browse-response", "fs.roots-response", "fs.op-response",
        "tool.op-response", "terminal.op-response", "terminal.output", "terminal.exit", "provider.op-response", "provider.event",
        "tool.background-complete", "tool.op-output", "node.update-response", "ping"]).has(msg.type)) {
      this.denyControl(client, "NODE_SCOPE_FORBIDDEN");
      return;
    }
    if (msg.type === "node.hello" || msg.type === "fs.register-node") {
      const id = (msg.payload as { id?: string } | undefined)?.id;
      const owner = id ? this.nodeCredentials.owner(id) : null;
      if (!id || (client.pairedNodeId && id !== client.pairedNodeId) || (owner && owner !== client.userId)) {
        this.denyControl(client, "NODE_FORBIDDEN"); return;
      }
    }
    if (isNodeMutation) {
      const id = ((msg.payload ?? msg) as { nodeId?: string }).nodeId;
      if (!id || !this.canAccessNode?.(id, client.userId)) { this.denyControl(client, "NODE_FORBIDDEN", nodeRequestId); return; }
    }
    switch (msg.type) {
      case "authenticate": {
        // Allow late authentication via message
        if (msg.token) {
          const ok = await this.authenticateClient(client, msg.token);
          if (ok) {
            this.send(client.ws, {
              type: "session.created",
              sessionId: client.sessionId ?? "",
              timestamp: new Date().toISOString(),
              payload: { authenticated: true, userId: client.userId },
            });
          }
        }
        break;
      }
      case "notification.read": {
        const sessionId = msg.sessionId;
        const id = (msg.payload as { id?: unknown } | null)?.id;
        if ((sessionId !== undefined && (typeof sessionId !== "string" || sessionId.length > 256))
            || typeof id !== "string" || !id || id.length > 512) {
          this.denyControl(client, "BAD_REQUEST");
          return;
        }
        if (!client.userId || (sessionId && !this.canAccessSession?.(sessionId, client.userId))) {
          this.denyControl(client, "SESSION_FORBIDDEN");
          return;
        }
        this.readNotification(client.userId, id, sessionId);
        return;
      }
      case "subscribe": {
        if (!client.authenticated) {
          this.send(client.ws, {
            type: "error",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { message: "Must authenticate before subscribing", code: "UNAUTHORIZED" },
          });
          return;
        }
        const requestedSessionId = msg.sessionId ?? null;
        if (
          requestedSessionId
          && this.canAccessSession
          && !this.canAccessSession(requestedSessionId, client.userId)
        ) {
          this.send(client.ws, {
            type: "error",
            sessionId: requestedSessionId,
            timestamp: new Date().toISOString(),
            payload: { message: "Session not found or access denied", code: "SESSION_FORBIDDEN" },
          });
          return;
        }
        client.sessionId = requestedSessionId;
        client.deviceId = msg.deviceId ?? null;
        console.log(`[screen-share] subscribe: clientId=${client.id} deviceId=${client.deviceId} sessionId=${client.sessionId}`);
        this.send(client.ws, {
          type: "session.created",
          sessionId: client.sessionId ?? "",
          timestamp: new Date().toISOString(),
          payload: { subscribed: true },
        });
        // Push full session state to the newly-subscribed client
        if (client.sessionId && this.onClientSubscribe) {
          this.onClientSubscribe(client.sessionId, client.id);
        }
        break;
      }
      case "resource.subscribe": {
        if (!client.authenticated) {
          this.send(client.ws, {
            type: "error",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { message: "Must authenticate before subscribing", code: "UNAUTHORIZED" },
          });
          return;
        }
        const resource = (msg.payload as { resource?: string } | undefined)?.resource;
        if (resource === "root:/chat-notifications") {
          const notifications = this.chatNotifications.list(client.userId!)
            .filter((state) => this.canAccessSession?.(state.sessionId, client.userId));
          this.send(client.ws, {
            type: "notification.snapshot", sessionId: "", timestamp: new Date().toISOString(),
            payload: { notifications, deliveries: this.userNotifications.list(client.userId!).filter(entry => !entry.external) },
          });
          return;
        }
        if (resource === "root:/nodes") {
          this.sendNodeRegistrySnapshot(client.ws);
          return;
        }
        if (resource === "root:/threads") {
          const userId = client.userId?.trim();
          if (!userId || !this.getThreadSnapshot) {
            this.send(client.ws, {
              type: "error",
              sessionId: client.sessionId ?? "",
              timestamp: new Date().toISOString(),
              payload: { message: "Thread registry unavailable" },
            });
            return;
          }
          this.send(client.ws, {
            type: "thread.updated",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: this.getThreadSnapshot(userId),
          });
          return;
        }
        if (resource === "root:/pending-consents") {
          const requests = (this.getPendingConsents?.() ?? []).filter((request) =>
            !this.canAccessSession || this.canAccessSession(request.sessionId, client.userId),
          );
          this.send(client.ws, {
            type: "consent.pending-snapshot",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { requests },
          });
          return;
        }
        if (resource === "root:/agent-control") {
          if (!client.userId || !this.getAgentControlState) return;
          this.send(client.ws, {
            type: "agent.halted", sessionId: "", timestamp: new Date().toISOString(),
            payload: this.getAgentControlState(client.userId),
          });
          return;
        }
        if (resource === "root:/pending-questions") {
          const requests = (this.getPendingQuestions?.() ?? []).filter((request) =>
            !this.canAccessSession || this.canAccessSession(request.sessionId, client.userId),
          );
          this.send(client.ws, {
            type: "user-question.pending-snapshot",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { requests },
          });
          return;
        }
        if (resource === "root:/session-wait") {
          const waits = (this.getSessionWaits?.() ?? []).filter((wait) =>
            !this.canAccessSession || this.canAccessSession(wait.sessionId, client.userId),
          );
          this.send(client.ws, {
            type: "session-wait.snapshot",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { waits },
          });
          return;
        }
        if (resource === "root:/streaming-sessions") {
          const userId = client.userId?.trim();
          if (!userId || !this.getStreamingSessionIds) {
            this.send(client.ws, {
              type: "error",
              sessionId: client.sessionId ?? "",
              timestamp: new Date().toISOString(),
              payload: { message: "Streaming session registry unavailable" },
            });
            return;
          }
          this.send(client.ws, {
            type: "session.streaming-snapshot",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { sessionIds: this.getStreamingSessionIds(userId) },
          });
          return;
        }
        if (resource === "root:/surfaces") {
          if (!this.getSurfaceSnapshot) {
            this.send(client.ws, {
              type: "error",
              sessionId: client.sessionId ?? "",
              timestamp: new Date().toISOString(),
              payload: { message: "Surface registry unavailable" },
            });
            return;
          }
          this.send(client.ws, {
            type: "surface.registry",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: this.getSurfaceSnapshot(client.userId),
          });
          return;
        }
        if (resource === "root:/browser") {
          const userId = client.userId ?? null;
          if (!this.getBrowserSnapshot) {
            this.send(client.ws, {
              type: "error",
              sessionId: client.sessionId ?? "",
              timestamp: new Date().toISOString(),
              payload: { message: "Browser collaboration registry unavailable" },
            });
            return;
          }
          this.send(client.ws, {
            type: "browser.updated" as any,
            sessionId: client.sessionId ?? "",
            timestamp: new Date().toISOString(),
            payload: this.getBrowserSnapshot(userId),
          });
          return;
        }
        this.send(client.ws, {
          type: "error",
          sessionId: client.sessionId ?? "",
          timestamp: new Date().toISOString(),
          payload: { message: `Unknown resource: ${resource ?? "undefined"}` },
        });
        break;
      }
      case "resource.unsubscribe": {
        break;
      }
      case "node.hello": {
        if (!client.authenticated) {
          this.send(client.ws, {
            type: "error",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { message: "Must authenticate before registering a node", code: "UNAUTHORIZED" },
          });
          return;
        }
        const payload = msg.payload as NodeHelloPayload | undefined;
        if (!payload?.id || !payload.platform) {
          this.send(client.ws, {
            type: "error",
            sessionId: client.sessionId ?? "",
            timestamp: new Date().toISOString(),
            payload: { message: "Invalid node.hello payload" },
          });
          return;
        }
        const name = this.reserveDeviceName(client, payload);
        if (name === null) return;
        client.deviceId = client.deviceId ?? payload.id;
        const node = this.nodeStates.upsertNode({
          id: payload.id,
          name,
          platform: payload.platform,
          role: payload.role ?? "remote",
          clientId: client.id,
          protocolVersion: payload.protocolVersion ?? NODE_PROTOCOL_VERSION,
          appVersion: typeof payload.appVersion === "string" && /^[0-9]+\.[0-9]+\.[0-9]+$/.test(payload.appVersion) ? payload.appVersion : undefined,
          capabilities: payload.capabilities,
        });
        if (!client.pairedNodeId && (msg.payload as { pairCredential?: boolean }).pairCredential) {
          const credential = this.nodeCredentials.issue(payload.id, client.userId!);
          if (credential) {
            this.send(client.ws, { type: "node.credential" as any, sessionId: "",
              timestamp: new Date().toISOString(), payload: { credential, nodeId: payload.id } });
            client.pairedNodeId = payload.id;
            client.nodeCredential = credential;
            client.expiresAt = undefined;
          }
        }
        this.broadcastNodeUpdate(node);
        this.broadcastNodePermissions();
        break;
      }
      case "nodes.list": {
        if (!client.authenticated) {
          this.send(client.ws, {
            type: "error",
            sessionId: client.sessionId ?? "",
            timestamp: new Date().toISOString(),
            payload: { message: "Must authenticate before listing nodes", code: "UNAUTHORIZED" },
          });
          return;
        }
        this.send(client.ws, {
          type: "nodes.permissions",
          sessionId: client.sessionId ?? "",
          timestamp: new Date().toISOString(),
          payload: { nodes: this.buildNodePermissionSnapshot() },
        });
        break;
      }
      case "nodes.get": {
        if (!client.authenticated) {
          this.send(client.ws, {
            type: "error",
            sessionId: client.sessionId ?? "",
            timestamp: new Date().toISOString(),
            payload: { message: "Must authenticate", code: "UNAUTHORIZED" },
          });
          return;
        }
        const nodeId = (msg.payload as { nodeId?: string } | undefined)?.nodeId;
        if (!nodeId) {
          this.send(client.ws, {
            type: "error",
            sessionId: client.sessionId ?? "",
            timestamp: new Date().toISOString(),
            payload: { message: "nodes.get requires nodeId", code: "BAD_REQUEST" },
          });
          return;
        }
        const node = this.buildNodePermissionSnapshot().find((n) => n.id === nodeId);
        this.send(client.ws, {
          type: "nodes.permissions",
          sessionId: client.sessionId ?? "",
          timestamp: new Date().toISOString(),
          payload: { nodes: node ? [node] : [] },
        });
        break;
      }
      case "nodes.update-permissions": {
        if (!client.authenticated) {
          sendNodeError("UNAUTHORIZED", "Must authenticate");
          return;
        }
        const p = (msg.payload ?? msg) as {
          nodeId?: string;
          grants?: Partial<Record<NodeCapability, boolean>>;
        };
        const { nodeId, grants } = p;
        if (!nodeId || !grants || typeof grants !== "object") {
          sendNodeError("BAD_REQUEST", "nodes.update-permissions requires nodeId and grants");
          return;
        }
        // Reject unknown capabilities to avoid silently persisting typos.
        const invalid = Object.keys(grants).find((k) => !isNodeCapability(k));
        if (invalid) {
          sendNodeError("BAD_REQUEST", `Unknown capability: ${invalid}`);
          return;
        }
        this.nodePermissions.updatePermissions(nodeId, grants);
        nodeSaved();
        break;
      }
      case "nodes.forget": {
        if (!client.authenticated) {
          sendNodeError("UNAUTHORIZED", "Must authenticate");
          return;
        }
        const nodeId = (msg.payload as { nodeId?: string } | undefined)?.nodeId;
        if (!nodeId || typeof nodeId !== "string") {
          sendNodeError("BAD_REQUEST", "nodes.forget requires nodeId");
          return;
        }
        if (this.nodeStates.getNode(nodeId)) {
          sendNodeError("NODE_ONLINE", "Disconnect this node before forgetting it");
          return;
        }
        if (!this.nodePermissions.forgetNode(nodeId)) {
          sendNodeError("NOT_FOUND", "Node not found");
          return;
        }
        nodeSaved();
        break;
      }
      case "terminal.subscribe": {
        if (!client.authenticated) {
          this.send(client.ws, {
            type: "error",
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { message: "Must authenticate before subscribing", code: "UNAUTHORIZED" },
          });
          return;
        }
        const subscription = msg as { terminalId?: string; outputOffset?: number; outputEndOffset?: number };
        const termId = subscription.terminalId;
        const outputOffset = typeof subscription.outputOffset === "number"
          && Number.isFinite(subscription.outputOffset)
          && subscription.outputOffset >= 0
          ? Math.trunc(subscription.outputOffset)
          : undefined;
        const outputEndOffset = typeof subscription.outputEndOffset === "number"
          && Number.isFinite(subscription.outputEndOffset)
          && subscription.outputEndOffset >= (outputOffset ?? 0)
          ? Math.trunc(subscription.outputEndOffset)
          : undefined;
        if (termId) {
          client.terminalSubscriptions.add(termId);
          this.send(client.ws, {
            type: "surface.connected",
            sessionId: client.sessionId ?? "",
            timestamp: new Date().toISOString(),
            payload: { terminalId: termId, subscribed: true },
          });
          // Replay buffered output so the client sees the shell banner/prompt
          if (this.onTerminalReplay) {
            const buffered = this.onTerminalReplay(termId, outputOffset, outputEndOffset);
            if (buffered) {
              const replay = this.currentTerminalStreamEvent(termId);
              this.send(client.ws, {
                type: "surface.connected",
                sessionId: client.sessionId ?? "",
                timestamp: new Date().toISOString(),
                payload: {
                  type: "terminal.output",
                  terminalId: termId,
                  data: buffered,
                  streamId: replay.streamId,
                  seq: replay.seq,
                  outputOffset: outputEndOffset,
                  replay: true,
                },
              });
            }
          }
        }
        if (termId && this.canAccessTerminal?.(termId, client.userId) && this.isTerminalClosed?.(termId)) {
          this.sendTerminalExit(client, termId, null);
        }
        break;
      }
      case "terminal.unsubscribe": {
        const tId = (msg as { terminalId?: string }).terminalId;
        if (tId) client.terminalSubscriptions.delete(tId);
        break;
      }
      case "terminal.input": {
        // Forward input to the terminal — handled by the caller who sets onTerminalInput
        const inputTermId = (msg as { terminalId?: string }).terminalId;
        const inputData = (msg as { data?: string }).data;
        if (inputTermId && inputData && this.onTerminalInput) {
          this.onTerminalInput(inputTermId, inputData);
        }
        break;
      }
      case "terminal.resize": {
        const resizeTermId = (msg as { terminalId?: string }).terminalId;
        const cols = (msg as { cols?: number }).cols;
        const rows = (msg as { rows?: number }).rows;
        if (resizeTermId && cols && rows && this.onTerminalResize) {
          this.onTerminalResize(resizeTermId, cols, rows);
        }
        break;
      }
      case "consent.approve": {
        const consentId = (msg as { requestId?: string }).requestId;
        if (consentId && this.onConsentApprove) {
          this.onConsentApprove(consentId);
        }
        break;
      }
      case "consent.reject": {
        const rejectId = (msg as { requestId?: string }).requestId;
        const reason = (msg as { reason?: string }).reason;
        if (rejectId && this.onConsentReject) {
          this.onConsentReject(rejectId, reason);
        }
        break;
      }
      // ── Screen sharing signaling ────────────────────────────────
      case "screen-share:offer": {
        const offer = msg.payload as ScreenShareOffer | undefined;
        if (offer) {
          console.log(`[screen-share] WS offer from client.device=${client.deviceId} host=${offer.hostDeviceId} session=${offer.sessionId?.slice(0, 8)}`);
          // Offer is sent BY the host; relay only to this session's viewers.
          this.relayShareSignal(offer.sessionId, client, msg);
        }
        break;
      }
      case "screen-share:answer": {
        const answer = msg.payload as ScreenShareAnswer | undefined;
        if (answer) {
          console.log(`[screen-share] WS answer from client.device=${client.deviceId} viewer=${answer.viewerDeviceId} session=${answer.sessionId?.slice(0, 8)}`);
          // Answer is sent BY the viewer; relay only to this session's host.
          this.relayShareSignal(answer.sessionId, client, msg);
        }
        break;
      }
      case "screen-share:ice-candidate": {
        const ice = msg.payload as ScreenShareIceCandidate | undefined;
        if (ice) {
          // ICE is relayed only within the session: connection details never
          // reach clients that are not part of this share.
          this.relayShareSignal(ice.sessionId, client, msg);
        }
        break;
      }
      case "screen-share:start-request": {
        const startReq = msg.payload as {
          hostDeviceId: string;
          sessionId?: string;
          viewerDeviceIds?: string[];
          chatId?: string | null;
          nodeId?: string | null;
          initiatedBy?: "user" | "agent";
          requireConsent?: boolean;
          reason?: string | null;
        } | undefined;
        const share = startReq?.sessionId ? this.screenShareSessionLookup?.(startReq.sessionId) : null;
        // Legacy client requests may only refer to an existing share and its
        // own viewer seat. Never relay caller-supplied consent or chat fields.
        if (!share || share.status !== "sharing" || !client.deviceId || !this.canAccessShare(client, share)
          || startReq?.hostDeviceId !== share.hostDeviceId
          || !share.viewers.some(viewer => viewer.deviceId === client.deviceId)) break;
        const denied = this.permissionDeniedError(share.hostDeviceId, "screen");
        if (denied) {
          this.send(client.ws, {
            type: "screen-share:start-error" as WsEvent["type"],
            sessionId: share.id,
            timestamp: new Date().toISOString(),
            payload: { error: denied.message, hostDeviceId: share.hostDeviceId },
          });
          break;
        }
        this.relayToDevice(share.hostDeviceId, client.deviceId, share, {
          type: "screen-share:start-request",
          payload: {
            sessionId: share.id, hostDeviceId: share.hostDeviceId, viewerDeviceIds: [client.deviceId],
            chatId: share.chatId, nodeId: share.nodeId, initiatedBy: share.initiatedBy,
            requireConsent: Boolean(share.chatId) || share.initiatedBy === "agent" || share.pendingApproval === true,
            reason: share.reason,
          },
        });
        break;
      }
      case "screen-share:stop-request": {
        const req = msg.payload as { sessionId?: string } | undefined;
        const share = req?.sessionId ? this.screenShareSessionLookup?.(req.sessionId) : null;
        if (share && client.deviceId === share.hostDeviceId && this.canAccessShare(client, share)) this.onScreenShareStop?.(share.id);
        break;
      }
      case "ui.state": {
        // Client is reporting a UI component state change (e.g. panel closed)
        const update = msg.payload as { sessionId?: string; key?: string; value?: unknown } | undefined;
        const uiSessionId = resolveSessionScopedClientTarget(client.sessionId, update?.sessionId);
        if (uiSessionId && update?.key && this.onUIStateUpdate) {
          this.onUIStateUpdate(uiSessionId, update.key, update.value ?? null, client.id);
        } else if (
          client.sessionId
          && typeof update?.sessionId === "string"
          && update.sessionId.length > 0
          && update.sessionId !== client.sessionId
        ) {
          this.send(client.ws, {
            type: "error",
            sessionId: client.sessionId,
            timestamp: new Date().toISOString(),
            payload: { message: "UI state target does not match the subscribed session", code: "SESSION_SCOPE_MISMATCH" },
          });
        }
        break;
      }
      case "messenger.register": {
        if (!client.userId) break;
        if ((msg.payload as { enabled?: unknown })?.enabled === true) {
          this.messenger.register(client.id, {
            userId: client.userId,
            active: () => this.hasAuthority(client) && client.ws.readyState === 1,
            send: request => this.send(client.ws, {
              type: "messenger.request", sessionId: "", timestamp: new Date().toISOString(), payload: request,
            }),
          });
        } else this.messenger.unregister(client.id);
        break;
      }
      case "messenger.result": {
        const payload = msg.payload as { requestId?: string; result?: MessengerToolResponse } | undefined;
        if (client.userId && typeof payload?.requestId === "string" && payload.result) {
          this.messenger.complete(client.id, client.userId, payload.requestId, payload.result);
        }
        break;
      }
      case "architecture.render-result": {
        const payload = msg.payload as {
          requestId?: string;
          ok?: boolean;
          error?: string;
        } | undefined;
        if (payload?.requestId) {
          const pending = this.pendingArchitectureRenders.get(payload.requestId);
          if (pending) {
            this.pendingArchitectureRenders.delete(payload.requestId);
            clearTimeout(pending.timer);
            if (payload.ok) {
              pending.resolve({ ok: true });
            } else {
              pending.resolve({ ok: false, error: payload.error ?? "Architecture render failed" });
            }
          }
        }
        break;
      }

      // ── Filesystem node protocol ────────────────────────────────
      case "fs.register-node": {
        const p = msg.payload as { id?: string; name?: string; platform?: string; providers?: string[]; providerStatuses?: FsNode["providerStatuses"]; confirmRegistration?: boolean } | undefined;
        if (p?.id && p.platform) {
          const existingNode = this.nodeStates.getNode(p.id);
          const platform = p.platform as FsNode["platform"];
          const name = this.reserveDeviceName(client, { id: p.id, name: p.name, platform, role: existingNode?.role });
          if (name === null) return;
          const node: FsNode = {
            id: p.id,
            name,
            platform,
            clientId: client.id,
            isGateway: false,
            providers: Array.isArray(p.providers) ? p.providers : undefined,
            providerStatuses: Array.isArray(p.providerStatuses) ? p.providerStatuses : undefined,
            registeredAt: new Date().toISOString(),
          };
          this.fsNodes.set(node.id, node);
          // `node.hello` arrives immediately before `fs.register-node` from the
          // same client and already assigned the authoritative role ("desktop"
          // in Desktop, "mobile" on phones). Keep it — hard-coding "remote"
          // here downgraded desktop nodes and hid them from computer-control
          // targeting (computer_tools only selects role === "desktop").
          this.nodeStates.upsertNode({
            id: node.id,
            name: node.name,
            platform: node.platform,
            role: existingNode?.role ?? "remote",
            clientId: client.id,
            capabilities: {
              providers: node.providers ?? [],
              // Union rather than replace: fs registration grants only
              // "filesystem", so preserve "terminal"/"computer" surfaces that
              // node.hello already declared.
              surfaces: Array.from(
                new Set<NodeSurfaceType>([...(existingNode?.capabilities.surfaces ?? []), "filesystem"]),
              ),
            },
          });
          console.log(`[ws] fs node registered: ${node.name} (${node.id}) on client ${client.id} — providers: ${node.providers?.join(", ") ?? "none"} — role: ${existingNode?.role ?? "remote"}`);
          if (p.confirmRegistration === true) this.sendDeviceRegistration(client, { id: node.id, name, ok: true });
          this.onFsNodeRegistered?.(node);
          // Notify all clients so frontends can refresh provider/device lists
          this.broadcastAll({
            type: "fs.node-registered" as WsEvent["type"],
            sessionId: "",
            timestamp: new Date().toISOString(),
            payload: { nodeId: node.id, name: node.name, platform: node.platform, providers: node.providers ?? [], providerStatuses: node.providerStatuses ?? [] },
          });
          const nodeState = this.nodeStates.getNode(node.id);
          if (nodeState) {
            this.broadcastNodeUpdate(nodeState);
          }
        }
        break;
      }

      // ── Remote provider operation responses ──────────────────────
      case "provider.op-response": {
        const resp = msg.payload as {
          requestId?: string;
          result?: unknown;
          error?: string;
        } | undefined;
        if (resp?.requestId) {
          const pending = this.pendingProviderOps.get(resp.requestId);
          if (pending) {
            this.pendingProviderOps.delete(resp.requestId);
            clearTimeout(pending.timer);
            if (resp.error) {
              pending.reject(new Error(resp.error));
            } else {
              pending.resolve(resp.result);
            }
          }
        }
        break;
      }
      case "provider.event": {
        // A remote node is forwarding a provider event (token, tool.start, etc.)
        const evtPayload = msg.payload as { sessionId?: string; event?: unknown } | undefined;
        if (evtPayload?.sessionId && evtPayload.event && this.onRemoteProviderEvent) {
          const metadata = this.nextOrderedStreamEvent(this.providerStreamState, "provider", evtPayload.sessionId);
          const evtMethod = (evtPayload.event as { method?: string })?.method;
          if (evtMethod && evtMethod !== "item/agentMessage/delta") {
            console.log(`[remote-event] session=${evtPayload.sessionId.slice(0, 8)} method=${evtMethod}`);
          }
          this.onRemoteProviderEvent(evtPayload.sessionId, evtPayload.event, metadata);
        }
        break;
      }
      case "fs.browse-response": {
        // A client responded to a fs browse request we proxied to it
        const resp = msg.payload as {
          requestId?: string;
          path?: string;
          parent?: string | null;
          entries?: FsBrowseEntry[];
          error?: string;
        } | undefined;
        if (resp?.requestId) {
          const pending = this.pendingFsBrowse.get(resp.requestId);
          if (pending) {
            this.pendingFsBrowse.delete(resp.requestId);
            clearTimeout(pending.timer);
            if (resp.error) {
              pending.reject(new Error(resp.error));
            } else {
              pending.resolve({
                path: resp.path ?? "",
                parent: resp.parent ?? null,
                entries: resp.entries ?? [],
              });
            }
          }
        }
        break;
      }
      case "fs.roots-response": {
        const resp = msg.payload as {
          requestId?: string;
          roots?: FsBrowseEntry[];
          error?: string;
        } | undefined;
        if (resp?.requestId) {
          const pending = this.pendingFsBrowse.get(resp.requestId);
          if (pending) {
            this.pendingFsBrowse.delete(resp.requestId);
            clearTimeout(pending.timer);
            if (resp.error) {
              pending.reject(new Error(resp.error));
            } else {
              pending.resolve({
                path: "",
                parent: null,
                entries: resp.roots ?? [],
              });
            }
          }
        }
        break;
      }

      // ── Remote tool execution responses ─────────────────────────
      case "tool.op-response": {
        const resp = msg.payload as {
          requestId?: string;
          result?: unknown;
          error?: string;
        } | undefined;
        if (resp?.requestId) {
          const pending = this.pendingToolOps.get(resp.requestId);
          if (pending?.clientId === client.id) {
            this.pendingToolOps.delete(resp.requestId);
            clearTimeout(pending.timer);
            if (resp.error) {
              pending.reject(new Error(resp.error));
            } else {
              pending.resolve(resp.result);
            }
          }
        }
        break;
      }
      // A background command the node was asked to run has finished. Nodes
      // have no other way to push this — the tool response returned as soon as
      // the command was spawned.
      case "tool.background-complete": {
        this.completeRemoteBackgroundCommand(
          client.id,
          msg.payload as { backgroundId?: string; exitCode?: number | null; output?: string } | undefined,
        );
        break;
      }
      case "tool.op-output": {
        const outPayload = msg.payload as {
          requestId?: string;
          chunk?: string;
        } | undefined;
        if (outPayload?.requestId && outPayload.chunk) {
          const pending = this.pendingToolOps.get(outPayload.requestId);
          if (pending?.clientId === client.id && pending.onOutputChunk) {
            const metadata = this.nextOrderedStreamEvent(this.toolStreamState, "tool", outPayload.requestId);
            pending.onOutputChunk(outPayload.chunk, metadata);
          }
        }
        break;
      }

      // ── Remote interactive terminal responses/events ──────────────
      case "terminal.op-response": {
        const resp = msg.payload as {
          requestId?: string;
          result?: unknown;
          error?: string;
        } | undefined;
        if (resp?.requestId) {
          const pending = this.pendingTerminalOps.get(resp.requestId);
          if (pending) {
            this.pendingTerminalOps.delete(resp.requestId);
            clearTimeout(pending.timer);
            if (resp.error) {
              pending.reject(new Error(resp.error));
            } else {
              pending.resolve(resp.result);
            }
          }
        }
        break;
      }
      case "terminal.output": {
        const out = msg.payload as { terminalId?: string; data?: string } | undefined;
        if (out?.terminalId && out.data && this.onRemoteTerminalOutput) {
          const node = this.nodeStates.listNodes().find((n) => this.nodeStates.getClientId(n.id) === client.id && this.nodeCredentials.owner(n.id) === client.userId);
          if (node) this.onRemoteTerminalOutput(out.terminalId, out.data, node.id);
        }
        break;
      }
      case "terminal.exit": {
        const out = msg.payload as { terminalId?: string; exitCode?: number | null; signal?: number | string | null } | undefined;
        if (out?.terminalId && this.onRemoteTerminalExit) {
          const node = this.nodeStates.listNodes().find((n) => this.nodeStates.getClientId(n.id) === client.id && this.nodeCredentials.owner(n.id) === client.userId);
          if (node) this.onRemoteTerminalExit(out.terminalId, out.exitCode ?? null, out.signal ?? null, node.id);
        }
        break;
      }

      case "node.update-response": {
        const response = msg.payload as { requestId?: string; result?: unknown; error?: string } | undefined;
        const pending = response?.requestId ? this.pendingNodeUpdates.get(response.requestId) : undefined;
        if (pending && pending.clientId === client.id && response?.requestId) {
          this.pendingNodeUpdates.delete(response.requestId);
          clearTimeout(pending.timer);
          if (response.error) pending.reject(new Error(response.error));
          else pending.resolve(response.result);
        }
        break;
      }

      // ── Generic fs operation responses (stat, read, write, list) ──
      case "fs.op-response": {
        const resp = msg.payload as {
          requestId?: string;
          result?: unknown;
          error?: string;
        } | undefined;
        if (resp?.requestId) {
          const pending = this.pendingFsOps.get(resp.requestId);
          if (pending) {
            this.pendingFsOps.delete(resp.requestId);
            clearTimeout(pending.timer);
            if (resp.error) {
              pending.reject(new Error(resp.error));
            } else {
              pending.resolve(resp.result);
            }
          }
        }
        break;
      }

      default: {
        this.send(client.ws, {
          type: "error",
          sessionId: client.sessionId ?? "",
          timestamp: new Date().toISOString(),
          payload: { message: `Unknown message type: ${msg.type}` },
        });
      }
    }
  }

  /** Send an event to a specific client by ID */
  sendToClient(clientId: string, event: WsEvent) {
    const client = this.clients.get(clientId);
    if (client && client.ws.readyState === 1) {
      this.send(client.ws, event);
    }
  }

  /** Broadcast an event to all clients subscribed to a session */
  broadcast(sessionId: string, event: WsEvent) {
    for (const client of this.clients.values()) {
      if (this.hasAuthority(client) && client.sessionId === sessionId && client.ws.readyState === 1
          && (!this.canAccessSession || this.canAccessSession(sessionId, client.userId))) {
        this.send(client.ws, event);
      }
    }
  }

  /** Broadcast to all connected clients with access to the event's scope. */
  broadcastAll(event: WsEvent, terminalId?: string) {
    for (const client of this.clients.values()) {
      if (this.hasAuthority(client) && !client.pairedNodeId && client.ws.readyState === 1
          && (terminalId
            ? this.canAccessTerminal?.(terminalId, client.userId)
            : !event.sessionId || !this.canAccessSession || this.canAccessSession(event.sessionId, client.userId))) {
        this.send(client.ws, event);
      }
    }
  }

  /**
   * Broadcast to every connected client for a user, regardless of which
   * session each client currently has subscribed. Used for cross-session
   * status (e.g. "this other chat is streaming") that must reach the sidebar
   * even when the browser tab is focused on a different session.
   */
  broadcastToUser(userId: string, event: WsEvent) {
    for (const client of this.clients.values()) {
      if (this.hasAuthority(client) && !client.pairedNodeId && client.userId === userId && client.ws.readyState === 1) {
        this.send(client.ws, event);
      }
    }
  }

  hasSessionSubscriber(sessionId: string): boolean {
    return [...this.clients.values()].some(client => client.sessionId === sessionId &&
      client.ws.readyState === 1 && this.hasAuthority(client) && !client.pairedNodeId &&
      (!this.canAccessSession || this.canAccessSession(sessionId, client.userId)));
  }

  /** Surfaces with at least one live client. `userId === null` means any user. */
  liveSurfaces(userId: string | null): Set<ClientSurface> {
    const surfaces = new Set<ClientSurface>();
    for (const client of this.clients.values()) {
      if (client.ws.readyState !== 1) continue;
      if (userId !== null && client.userId !== userId) continue;
      surfaces.add(client.surface);
    }
    return surfaces;
  }

  /**
   * Fan an event out per-client, letting the caller tailor the payload to the
   * receiving client's surface. Attention uses this so the Desktop app and a
   * browser tab on the same machine agree on which one shows the OS toast.
   */
  broadcastBySurface(userId: string | null, build: (surface: ClientSurface) => WsEvent) {
    for (const client of this.clients.values()) {
      if (client.ws.readyState !== 1) continue;
      if (userId !== null && client.userId !== userId) continue;
      this.send(client.ws, build(client.surface));
    }
  }

  /** Send a typed UI command to all clients subscribed to the session (server → frontend) */
  sendUICommand(command: UICommandPayload, sessionId = "") {
    const event: WsEvent = {
      type: "ui.command",
      sessionId,
      timestamp: new Date().toISOString(),
      payload: command,
    };
    // Use session-scoped broadcast if sessionId is provided, otherwise all clients
    if (sessionId) {
      this.broadcast(sessionId, event);
    } else {
      this.broadcastAll(event);
    }
  }

  waitForArchitectureRenderResult(
    requestId: string,
    timeoutMs = 10_000,
  ): Promise<{ ok: true } | { ok: false; error: string }> {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingArchitectureRenders.delete(requestId);
        reject(new Error("Timed out waiting for architecture render result"));
      }, timeoutMs);
      this.pendingArchitectureRenders.set(requestId, { resolve, reject, timer });
    });
  }

  /**
   * Broadcast to all clients subscribed to a session, excluding one client.
   * Used to relay state changes to other clients without echoing back to the sender.
   */
  broadcastExcluding(sessionId: string, excludeClientId: string, event: WsEvent) {
    for (const client of this.clients.values()) {
      if (client.id === excludeClientId) continue;
      if (this.hasAuthority(client) && client.sessionId === sessionId && client.ws.readyState === 1
          && (!this.canAccessSession || this.canAccessSession(sessionId, client.userId))) {
        this.send(client.ws, event);
      }
    }
  }

  /**
   * Announce that a terminal tool call has claimed (or released) a terminal.
   *
   * The running tool card needs the terminal id and output offset *while* the
   * command runs, not after it returns — that is the only way it can attach a
   * live terminal instead of a dead text box. The owning session's clients get
   * it, plus the owner's other clients so a card rendered against a sub-agent
   * session (which the socket is not subscribed to) still attaches.
   */
  broadcastTerminalExecution(
    sessionId: string,
    userId: string | undefined,
    payload: TerminalExecutionPayload,
  ) {
    const event: WsEvent = {
      type: "terminal.execution",
      sessionId,
      timestamp: new Date().toISOString(),
      payload,
    };
    for (const client of this.clients.values()) {
      if (!this.hasAuthority(client) || client.pairedNodeId || client.ws.readyState !== 1) continue;
      if (client.sessionId !== sessionId && !(userId && client.userId === userId)) continue;
      if (this.canAccessTerminal && !this.canAccessTerminal(payload.terminalId, client.userId)) continue;
      this.send(client.ws, event);
    }
  }

  /** Send terminal output data to all clients subscribed to this terminal */
  broadcastTerminalOutput(terminalId: string, data: string, outputOffset?: number) {
    const stream = this.nextTerminalStreamEvent(terminalId);
    for (const client of this.clients.values()) {
      if (this.hasAuthority(client) && this.canAccessTerminal?.(terminalId, client.userId)
          && client.terminalSubscriptions.has(terminalId) && client.ws.readyState === 1) {
        this.send(client.ws, {
          type: "surface.connected", // reuse event type
          sessionId: client.sessionId ?? "",
          timestamp: new Date().toISOString(),
          payload: { type: "terminal.output", terminalId, data, streamId: stream.streamId, seq: stream.seq, outputOffset },
        });
      }
    }
  }

  private sendTerminalExit(client: ConnectedClient, terminalId: string, exitCode: number | null) {
    this.send(client.ws, {
      type: "surface.connected",
      sessionId: client.sessionId ?? "",
      timestamp: new Date().toISOString(),
      payload: { type: "terminal.exit", terminalId, exitCode },
    });
  }

  broadcastTerminalExit(terminalId: string, exitCode: number | null) {
    for (const client of this.clients.values()) {
      if (this.hasAuthority(client) && this.canAccessTerminal?.(terminalId, client.userId)
          && client.terminalSubscriptions.has(terminalId) && client.ws.readyState === 1) {
        this.sendTerminalExit(client, terminalId, exitCode);
      }
    }
  }

  isTerminalClosed?: (terminalId: string) => boolean;
  isValidUser?: (userId: string) => boolean;
  canAccessTerminal?: (terminalId: string, userId: string | null) => boolean;
  canAccessConsent?: (requestId: string, userId: string | null) => boolean;
  isGatewayOwner?: (userId: string) => boolean;
  private reserveDeviceName(
    client: ConnectedClient,
    identity: Pick<NodeHelloPayload, "id" | "platform" | "role"> & { name?: string },
  ): string | null {
    const name = typeof identity.name === "string" ? normalizeDeviceName(identity.name) : "";
    let code: Extract<DeviceRegistrationResult, { ok: false }>["code"] | null = "INVALID_DEVICE_NAME";
    if (isAllowedDeviceName(name)) {
      code = this.nodePermissions.ensureNodeSeen({ ...identity, name }, client.userId);
      if (!code && this.nodeCredentials.bind(identity.id, client.userId!)) return name;
    }
    this.sendDeviceRegistration(client, { id: identity.id, name, ok: false, code: code ?? "DEVICE_REGISTRATION_FAILED" });
    return null;
  }

  private sendDeviceRegistration(client: ConnectedClient, payload: DeviceRegistrationResult): void {
    this.send(client.ws, {
      type: "node.registration",
      sessionId: "",
      timestamp: new Date().toISOString(),
      payload,
    });
  }

  canAccessNode?: (nodeId: string, userId: string | null) => boolean;

  revokeNodeCredentials(nodeId: string, userId: string): boolean {
    if (!this.nodeCredentials.revoke(nodeId, userId)) return false;
    for (const client of this.clients.values()) {
      if (client.pairedNodeId === nodeId) {
        client.authenticated = false;
        client.ws.close(4001, "Node credential revoked");
      }
    }
    return true;
  }

  private hasAuthority(client: ConnectedClient): boolean {
    return Boolean(client.authenticated && client.userId
      && (client.expiresAt === undefined || client.expiresAt > Date.now())
      && (!this.isValidUser || this.isValidUser(client.userId))
      && (!client.nodeCredential || Boolean(this.nodeCredentials.resolve(client.nodeCredential))));
  }

  private denyControl(client: ConnectedClient, code: string, requestId?: string): void {
    this.send(client.ws, { type: "error", sessionId: client.sessionId ?? "",
      timestamp: new Date().toISOString(), payload: { code, message: "Authentication or access required", requestId } });
  }

  /** Callback for terminal input from WS clients */
  onTerminalInput?: (terminalId: string, data: string) => void;
  /** Callback for terminal resize from WS clients */
  onTerminalResize?: (terminalId: string, cols: number, rows: number) => void;
  /** Callback to replay buffered output when a client subscribes to a terminal */
  onTerminalReplay?: (terminalId: string, outputOffset?: number, outputEndOffset?: number) => string | null;
  /** Callback for consent approval from WS clients */
  onConsentApprove?: (requestId: string) => void;
  /** Callback for consent rejection from WS clients */
  onConsentReject?: (requestId: string, reason?: string) => void;
  /** Callback when a client updates UI component state (panel open/close) */
  onUIStateUpdate?: (sessionId: string, key: string, value: unknown | null, clientId: string) => void;
  /** Authorize a client before binding its socket to a session. */
  canAccessSession?: (sessionId: string, userId: string | null) => boolean;
  /** Callback when a client subscribes to a session — used to push full state */
  onClientSubscribe?: (sessionId: string, clientId: string) => void;
  /** Callback when a screen-share start is requested via WS */
  onScreenShareStart?: (hostDeviceId: string, viewerDeviceIds?: string[]) => void;
  /** Callback when a screen-share stop is requested via WS */
  onScreenShareStop?: (sessionId: string) => void;
  /** Called after a node's owning connection has been removed. */
  onNodeDisconnected?: (nodeId: string) => void;
  /**
   * Resolves a share session so signaling can be delivered to its members
   * only. Wired to the screen-share service at startup.
   */
  screenShareSessionLookup?: (sessionId: string) => ScreenShareSessionState | null;
  /** Callback when a remote node sends a provider event (token, tool.start, etc.) */
  onRemoteProviderEvent?: (sessionId: string, event: unknown, metadata?: { streamId: string; seq: number }) => void;
  /** Callback when a remote node emits interactive terminal output. */
  onRemoteTerminalOutput?: (terminalId: string, data: string, nodeId?: string) => void;
  /** Callback when a remote node reports interactive terminal exit. */
  onRemoteTerminalExit?: (terminalId: string, exitCode: number | null, signal: number | string | null, nodeId?: string) => void;

  /** Called when a filesystem node (desktop/mobile) registers. */
  onFsNodeRegistered?: (node: FsNode) => void;

  private getTerminalStreamState(terminalId: string) {
    let state = this.terminalStreamState.get(terminalId);
    if (!state) {
      state = { nextSeq: 1, streamId: `terminal:${terminalId}` };
      this.terminalStreamState.set(terminalId, state);
    }
    return state;
  }

  private nextTerminalStreamEvent(terminalId: string) {
    const state = this.getTerminalStreamState(terminalId);
    const event = { streamId: state.streamId, seq: state.nextSeq };
    state.nextSeq += 1;
    return event;
  }

  private currentTerminalStreamEvent(terminalId: string) {
    const state = this.getTerminalStreamState(terminalId);
    return { streamId: state.streamId, seq: Math.max(0, state.nextSeq - 1) };
  }

  private nextOrderedStreamEvent(
    stateMap: Map<string, { nextSeq: number; streamId: string }>,
    kind: string,
    id: string,
  ) {
    let state = stateMap.get(id);
    if (!state) {
      state = { nextSeq: 1, streamId: `${kind}:${id}` };
      stateMap.set(id, state);
    }
    const event = { streamId: state.streamId, seq: state.nextSeq };
    state.nextSeq += 1;
    return event;
  }

  // ── Screen sharing helpers ────────────────────────────────────────

  private canAccessShare(client: ConnectedClient, share: ScreenShareSessionState): boolean {
    return this.hasAuthority(client) && (!share.chatId || this.canAccessSession?.(share.chatId, client.userId) === true);
  }

  /** Relay a signaling message to a specific device ID */
  private relayToDevice(
    targetDeviceId: string,
    fromDeviceId: string | null,
    share: ScreenShareSessionState,
    msg: { type: string; payload?: unknown },
  ) {
    let sent = false;
    for (const client of this.clients.values()) {
      if (client.deviceId === fromDeviceId) continue;
      if (client.ws.readyState !== 1) continue;
      if (client.deviceId !== targetDeviceId || !this.canAccessShare(client, share)) continue;
      console.log(`[screen-share] relayToDevice: ${msg.type} from=${fromDeviceId} → ${targetDeviceId}`);
      this.send(client.ws, {
        type: msg.type as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: msg.payload,
      });
      sent = true;
    }
    if (!sent) {
      const ids = [...this.clients.values()].map(c => c.deviceId).filter(Boolean);
      console.warn(`[screen-share] relayToDevice: target ${targetDeviceId} NOT FOUND, connected=[${ids.join(',')}]`);
    }
  }

  /** Deliver chat-owned share state only to users who can access that chat. */
  broadcastScreenShareState(state: ScreenShareSessionState) {
    for (const client of this.clients.values()) {
      if (!this.canAccessShare(client, state) || client.ws.readyState !== 1) continue;
      this.send(client.ws, {
        type: "screen-share:state-update" as WsEvent["type"],
        sessionId: "", timestamp: new Date().toISOString(), payload: state,
      });
    }
  }

  /** Tell authorized surfaces who is driving the shared screen. */
  broadcastScreenShareControlHandoff(sessionId: string, controlOwner: "user" | "agent") {
    const share = this.screenShareSessionLookup?.(sessionId);
    if (!share) return;
    for (const client of this.clients.values()) {
      if (!this.canAccessShare(client, share) || client.ws.readyState !== 1) continue;
      this.send(client.ws, {
        type: "screen-share:control-handoff" as WsEvent["type"],
        sessionId: "", timestamp: new Date().toISOString(), payload: { sessionId, controlOwner },
      });
    }
  }

  /** Relay SDP/ICE only between approved, active participants of this share. */
  private relayShareSignal(sessionId: string | null | undefined, sender: ConnectedClient, msg: { type: string; payload?: unknown }) {
    const session = sessionId ? this.screenShareSessionLookup?.(sessionId) : null;
    const fromDeviceId = sender.deviceId;
    if (!session || session.status !== "sharing" || session.pendingApproval || !fromDeviceId || !this.canAccessShare(sender, session)) return;
    const viewers = new Set(session.viewers.map((viewer) => viewer.deviceId));
    const isHost = fromDeviceId === session.hostDeviceId;
    if (!isHost && !viewers.has(fromDeviceId)) return;
    const payload = msg.payload as Record<string, unknown> | undefined;
    if (msg.type === "screen-share:offer" && (!isHost || payload?.hostDeviceId !== fromDeviceId)) return;
    if (msg.type === "screen-share:answer" && (isHost || payload?.viewerDeviceId !== fromDeviceId)) return;
    if (msg.type === "screen-share:ice-candidate" && payload?.fromDeviceId !== fromDeviceId) return;

    // Each WebRTC peer has its own SDP and ICE. An older host may omit a
    // destination for a single viewer; a multi-viewer share must name it.
    const target = payload?.toDeviceId;
    if (target !== undefined && (typeof target !== "string" || !target)) return;
    let recipient: string;
    if (isHost) {
      if (typeof target === "string") {
        if (!viewers.has(target)) return;
        recipient = target;
      } else {
        if (viewers.size !== 1) return;
        recipient = [...viewers][0]!;
      }
    } else {
      if (target !== undefined && target !== session.hostDeviceId) return;
      recipient = session.hostDeviceId;
    }

    for (const client of this.clients.values()) {
      if (client.deviceId !== recipient || client.ws.readyState !== 1 || !this.canAccessShare(client, session)) continue;
      this.send(client.ws, {
        type: msg.type as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: msg.payload,
      });
    }
  }

  /**
   * Send a screen-share start-request to the host and viewer devices only.
   * Used by tools/routes when the session is created server-side and the host
   * device needs to be told to begin capture (and viewers to prepare).
   */
  sendScreenShareStartRequest(
    sessionId: string,
    hostDeviceId: string,
    viewerDeviceIds?: string[],
    extras?: {
      chatId?: string | null;
      nodeId?: string | null;
      initiatedBy?: "user" | "agent";
      requireConsent?: boolean;
      reason?: string | null;
    },
  ) {
    const targets = new Set<string>([hostDeviceId, ...(viewerDeviceIds ?? [])]);
    const allDeviceIds = [...this.clients.values()].map(c => c.deviceId).filter(Boolean);
    console.log(`[screen-share] sendScreenShareStartRequest: session=${sessionId.slice(0, 8)} host=${hostDeviceId} viewers=[${(viewerDeviceIds ?? []).join(',')}] connected=[${allDeviceIds.join(',')}] chat=${extras?.chatId ?? '-'} initiatedBy=${extras?.initiatedBy ?? 'user'}`);
    let sentCount = 0;
    for (const client of this.clients.values()) {
      if (client.ws.readyState !== 1 || !this.hasAuthority(client)) continue;
      if (!client.deviceId || !targets.has(client.deviceId)) continue;
      if (extras?.chatId && this.canAccessSession?.(extras.chatId, client.userId) !== true) continue;
      console.log(`[screen-share]   → start-request to device=${client.deviceId}`);
      sentCount++;
      this.send(client.ws, {
        type: "screen-share:start-request" as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { sessionId, hostDeviceId, viewerDeviceIds, ...extras },
      });
    }
    console.log(`[screen-share]   sent to ${sentCount} client(s)`);
  }

  /** Broadcast an fs.node-disconnected event when a client with FsNodes disconnects. */
  private broadcastFsNodeChange(clientId: string): void {
    // Find FsNodes owned by this client
    for (const [id, node] of this.fsNodes) {
      if (node.clientId === clientId && !node.isGateway) {
        this.fsNodes.delete(id);
        this.broadcastAll({
          type: "fs.node-disconnected" as WsEvent["type"],
          sessionId: "",
          timestamp: new Date().toISOString(),
          payload: { nodeId: id },
        });
        console.log(`[ws] fs node disconnected: ${node.name} (${id}) — client ${clientId} gone`);
      }
    }
  }

  /** Find all connected device IDs */
  getConnectedDeviceIds(): string[] {
    const ids = new Set<string>();
    for (const node of this.nodeStates.listNodes()) {
      if (node.role !== "gateway") ids.add(node.id);
    }
    for (const client of this.clients.values()) {
      if (client.authenticated && client.deviceId) {
        ids.add(client.deviceId);
      }
    }
    return [...ids];
  }

  // ── Filesystem node helpers ─────────────────────────────────────

  /** List all registered filesystem nodes */
  getFsNodes(): FsNode[] {
    // Clean up nodes whose client has disconnected
    for (const [id, node] of this.fsNodes) {
      if (!node.isGateway && !this.clients.has(node.clientId)) {
        this.fsNodes.delete(id);
      }
    }
    return [...this.fsNodes.values()];
  }

  /** Register the gateway itself as a filesystem node */
  registerGatewayFsNode(node: FsNode) {
    this.fsNodes.set(node.id, node);
    this.nodeStates.upsertNode({
      id: node.id,
      name: node.name,
      platform: node.platform,
      role: "gateway",
      clientId: node.clientId,
      isGateway: true,
      capabilities: {
        providers: node.providers ?? [],
        surfaces: ["filesystem"],
      },
    });
  }

  getNodeRegistry(): NodeRegistrySnapshot {
    return this.nodeStates.getSnapshot();
  }

  listResourceWorkers(userId: string) {
    return this.nodeStates.listNodes().flatMap((node) => {
      if (node.role !== "desktop" || node.platform !== "windows" || node.lifecycle !== "ready"
        || !node.capabilities.tools.includes("resource.worker")) return [];
      const remote = this.fsNodes.get(node.id);
      const client = remote && this.clients.get(remote.clientId);
      if (!client || client.userId !== userId || !this.hasAuthority(client) || client.ws.readyState !== 1) return [];
      return [{ id: node.id, name: node.name,
        sharing: node.capabilities.tools.includes("resource.worker.sharing"),
        terminalGranted: this.nodePermissions.isGranted(node.id, "terminal"),
      }];
    });
  }

  listUpdateNodes(userId: string) {
    return this.nodeStates.listNodes().filter((node) => this.nodeCredentials.owner(node.id) === userId && node.capabilities.gatewayUpdate).map((node) => ({
      id: node.id, name: node.name, appVersion: node.appVersion, online: node.lifecycle === "ready",
      granted: this.nodePermissions.isGranted(node.id, "update"),
    }));
  }

  proxyNodeUpdate(nodeId: string, userId: string, version: string): Promise<unknown> {
    const node = this.nodeStates.getNode(nodeId);
    const clientId = this.nodeStates.getClientId(nodeId);
    const client = clientId ? this.clients.get(clientId) : undefined;
    if (!node || !node.capabilities.gatewayUpdate || !client || client.pairedNodeId !== nodeId || this.nodeCredentials.owner(nodeId) !== userId || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      return Promise.reject(new Error("Node is unavailable or does not support updates"));
    }
    const denied = this.permissionDeniedError(nodeId, "update");
    if (denied) return Promise.reject(denied);
    const requestId = nanoid();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { this.pendingNodeUpdates.delete(requestId); reject(new Error("Update status is unknown: request timed out. Check the node version before retrying.")); }, 120_000);
      this.pendingNodeUpdates.set(requestId, { clientId: client.id, resolve, reject, timer });
      this.send(client.ws, { type: "node.update-request" as WsEvent["type"], sessionId: "", timestamp: new Date().toISOString(), payload: { requestId, version } });
    });
  }

  /**
   * Proxy a browse request to a remote filesystem node.
   * Sends a WS message to the owning client and waits for a response.
   */
  proxyFsBrowse(nodeId: string, path: string): Promise<{ path: string; parent: string | null; entries: FsBrowseEntry[] }> {
    const node = this.fsNodes.get(nodeId);
    if (!node) return Promise.reject(new Error(`Unknown filesystem node: ${nodeId}`));
    if (node.isGateway) return Promise.reject(new Error("Use local browse for gateway node"));
    const client = this.clients.get(node.clientId);
    if (!client || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      return Promise.reject(new Error(`Node ${nodeId} is not connected`));
    }
    const requestId = nanoid();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingFsBrowse.delete(requestId);
        reject(new Error("Browse request timed out"));
      }, 10000);
      this.pendingFsBrowse.set(requestId, { resolve, reject, timer });
      this.send(client.ws, {
        type: "fs.browse-request" as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { requestId, path },
      });
    });
  }

  /**
   * Proxy a roots request to a remote filesystem node.
   */
  proxyFsRoots(nodeId: string): Promise<FsBrowseEntry[]> {
    const node = this.fsNodes.get(nodeId);
    if (!node) return Promise.reject(new Error(`Unknown filesystem node: ${nodeId}`));
    if (node.isGateway) return Promise.reject(new Error("Use local roots for gateway node"));
    const denied = this.permissionDeniedError(nodeId, "filesystem");
    if (denied) return Promise.reject(denied);
    const client = this.clients.get(node.clientId);
    if (!client || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      return Promise.reject(new Error(`Node ${nodeId} is not connected`));
    }
    const requestId = nanoid();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingFsBrowse.delete(requestId);
        reject(new Error("Roots request timed out"));
      }, 10000);
      this.pendingFsBrowse.set(requestId, {
        resolve: (resp) => resolve(resp.entries),
        reject,
        timer,
      });
      this.send(client.ws, {
        type: "fs.roots-request" as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { requestId },
      });
    });
  }

  // ── Generic fs operation proxy ──────────────────────────────────────

  /**
   * Send a filesystem operation request to a remote node and wait for the response.
   * Used for stat, read, write, list, exists, readdir, mkdir, etc.
   */
  proxyFsOp<T = unknown>(nodeId: string, op: string, params: Record<string, unknown>, timeoutMs = 30000): Promise<T> {
    const node = this.fsNodes.get(nodeId);
    if (!node) return Promise.reject(new Error(`Unknown filesystem node: ${nodeId}`));
    if (node.isGateway) return Promise.reject(new Error("Use local operations for gateway node"));
    const denied = this.permissionDeniedError(nodeId, "filesystem");
    if (denied) return Promise.reject(denied);
    const client = this.clients.get(node.clientId);
    if (!client || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      return Promise.reject(new Error(`Node ${nodeId} is not connected`));
    }
    const requestId = nanoid();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingFsOps.delete(requestId);
        reject(new Error(`Fs operation '${op}' timed out on node ${nodeId}`));
      }, timeoutMs);
      this.pendingFsOps.set(requestId, { resolve: resolve as (v: unknown) => void, reject, timer });
      this.send(client.ws, {
        type: "fs.op-request" as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { requestId, op, ...params },
      });
    });
  }

  /**
   * Route-boundary enforcement gate. Returns a `permission_denied` error (and
   * records it to the audit trail) when the target node lacks the grant for a
   * capability; returns null when the node is allowed to proceed. DENY-ALL is
   * the default, so a node with no permission rows cannot run anything here.
   */
  private permissionDeniedError(nodeId: string, capability: NodeCapability): Error | null {
    if (this.nodePermissions.isGranted(nodeId, capability)) return null;
    const err = new Error(`permission_denied: node ${nodeId} not granted ${capability}`);
    this.nodePermissions.logDenied(nodeId, capability, err.message);
    return err;
  }

  /** Map a remote agent tool name onto the node capability it exercises. */
  private capabilityForTool(tool: string, args: Record<string, unknown>): NodeCapability | undefined {
    return nodeCapabilityForTool(tool, args);
  }

  /** Check if a node ID refers to a remote (non-gateway) node */
  isRemoteNode(nodeId: string): boolean {
    if (!nodeId || nodeId === "gateway") return false;
    const node = this.fsNodes.get(nodeId);
    return !!node && !node.isGateway;
  }

  /**
   * Find the remote node whose device ID matches a given filesystem path's origin.
   * Used to route provider operations to the device that owns a repo.
   * Returns undefined if the path belongs to the gateway or no matching node is found.
   */
  findNodeByDeviceId(deviceId: string): FsNode | undefined {
    // Clean up disconnected nodes first
    for (const [id, node] of this.fsNodes) {
      if (!node.isGateway && !this.clients.has(node.clientId)) {
        this.fsNodes.delete(id);
      }
    }
    for (const node of this.fsNodes.values()) {
      if (node.id === deviceId && !node.isGateway) return node;
    }
    return undefined;
  }

  /**
   * Send an acknowledged interactive terminal operation to a remote node.
   * Used for terminal creation and shutdown where callers need failure details.
   */
  proxyTerminalOp<T = unknown>(
    nodeId: string,
    op: string,
    params: Record<string, unknown>,
    timeoutMs = 30_000,
  ): Promise<T> {
    const node = this.fsNodes.get(nodeId);
    if (!node) return Promise.reject(new Error(`Unknown node: ${nodeId}`));
    if (node.isGateway) return Promise.reject(new Error("Use local terminal for gateway node"));
    const denied = this.permissionDeniedError(nodeId, "terminal");
    if (denied) return Promise.reject(denied);
    const client = this.clients.get(node.clientId);
    if (!client || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      return Promise.reject(new Error(`Node ${nodeId} is not connected`));
    }
    // Fast-fail interactive terminal ops on nodes that don't claim support.
    // Older nodes advertise a "terminal" surface (subscribe/output) but never
    // answer terminal.op-request; without this guard the request hangs for the
    // full timeout and the client's terminal panel appears stuck.
    if (op === "start") {
      const nodeState = this.nodeStates.getNode(nodeId);
      if (nodeState && !nodeState.capabilities.interactiveTerminal) {
        return Promise.reject(
          new Error(
            `Node ${node.name || nodeId} does not support interactive terminals (update the desktop app)`,
          ),
        );
      }
    }
    const requestId = nanoid();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingTerminalOps.delete(requestId);
        reject(new Error(`Terminal operation '${op}' timed out on node ${nodeId}`));
      }, timeoutMs);
      this.pendingTerminalOps.set(requestId, { resolve: resolve as (v: unknown) => void, reject, timer });
      this.send(client.ws, {
        type: "terminal.op-request" as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { requestId, op, ...params },
      });
    });
  }

  /**
   * Send a fire-and-forget interactive terminal operation to a remote node.
   * Used for high-volume input and resize events.
   */
  sendTerminalOp(nodeId: string, op: string, params: Record<string, unknown>): void {
    const node = this.fsNodes.get(nodeId);
    if (!node) throw new Error(`Unknown node: ${nodeId}`);
    if (node.isGateway) throw new Error("Use local terminal for gateway node");
    const denied = this.permissionDeniedError(nodeId, "terminal");
    if (denied) throw denied;
    const client = this.clients.get(node.clientId);
    if (!client || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      throw new Error(`Node ${nodeId} is not connected`);
    }
    this.send(client.ws, {
      type: "terminal.op-request" as WsEvent["type"],
      sessionId: "",
      timestamp: new Date().toISOString(),
      payload: { op, ...params },
    });
  }

  /**
   * Send a tool execution request to a remote node and wait for the result.
   * Used to delegate Jait tool calls (terminal.run, file.write, etc.) to nodes.
   */
  proxyToolOp<T = unknown>(
    nodeId: string,
    tool: string,
    args: Record<string, unknown>,
    options: {
      timeoutMs?: number;
      sessionId?: string;
      userId?: string;
      projectRoot?: string;
      onOutputChunk?: (chunk: string, metadata?: ToolOutputStreamMetadata) => void;
      /** Correlation id for a background command the node should report back on. */
      backgroundId?: string;
    } = {},
  ): Promise<T> {
    const { timeoutMs = 120_000, sessionId, projectRoot, onOutputChunk, backgroundId } = options;
    const node = this.fsNodes.get(nodeId);
    if (!node) return Promise.reject(new Error(`Unknown node: ${nodeId}`));
    if (node.isGateway) return Promise.reject(new Error("Use local execution for gateway node"));
    const cap = this.capabilityForTool(tool, args);
    if (cap) {
      const denied = this.permissionDeniedError(nodeId, cap);
      if (denied) return Promise.reject(denied);
    }
    const client = this.clients.get(node.clientId);
    if (!client || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      return Promise.reject(new Error(`Node ${nodeId} is not connected`));
    }
    if (tool === "resource.worker" && (!options.userId || client.userId !== options.userId
      || !this.nodeStates.getNode(nodeId)?.capabilities.tools.includes(tool))) {
      return Promise.reject(new Error("PC resource worker is unavailable"));
    }
    const requestId = nanoid();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingToolOps.delete(requestId);
        reject(new Error(`Tool '${tool}' timed out on node ${nodeId}`));
      }, timeoutMs);
      this.pendingToolOps.set(requestId, { clientId: client.id, resolve: resolve as (v: unknown) => void, reject, timer, onOutputChunk });
      this.send(client.ws, {
        type: "tool.op-request" as WsEvent["type"],
        sessionId: sessionId ?? "",
        timestamp: new Date().toISOString(),
        payload: { requestId, tool, args, sessionId, projectRoot, backgroundId },
      });
    });
  }

  /**
   * Reserve a correlation id for a background command about to be dispatched
   * to a node. Registering *before* dispatch means a command that finishes
   * almost immediately still finds its registration when it reports back.
   */
  registerRemoteBackgroundCommand(options: {
    nodeId: string;
    sessionId: string;
    command: string;
    maxWatchMs?: number;
  }): string {
    const backgroundId = nanoid();
    const maxWatchMs = options.maxWatchMs ?? REMOTE_BACKGROUND_MAX_WATCH_MS;
    const timer = setTimeout(() => {
      if (!this.remoteBackgroundCommands.delete(backgroundId)) return;
      console.warn(
        `[ws] giving up on remote background command "${options.command.slice(0, 80)}" on node ${options.nodeId} ` +
          `after ${Math.round(maxWatchMs / 60_000)}min — no completion reported`,
      );
    }, maxWatchMs);
    if (timer.unref) timer.unref();
    this.remoteBackgroundCommands.set(backgroundId, {
      nodeId: options.nodeId,
      sessionId: options.sessionId,
      command: options.command,
      startedAt: Date.now(),
      timer,
    });
    return backgroundId;
  }

  /** Drop a reservation whose dispatch failed (the node never got the command). */
  unregisterRemoteBackgroundCommand(backgroundId: string): void {
    const entry = this.remoteBackgroundCommands.get(backgroundId);
    if (!entry) return;
    clearTimeout(entry.timer);
    this.remoteBackgroundCommands.delete(backgroundId);
  }

  /** Hand a node-reported completion to the background-command monitor. */
  private completeRemoteBackgroundCommand(
    clientId: string,
    payload: { backgroundId?: string; exitCode?: number | null; output?: string } | undefined,
  ): void {
    const backgroundId = payload?.backgroundId;
    if (!backgroundId) return;
    const entry = this.remoteBackgroundCommands.get(backgroundId);
    if (!entry) return;

    // Only the node the command was dispatched to may complete it.
    const node = this.fsNodes.get(entry.nodeId);
    if (!node || node.clientId !== clientId) {
      console.warn(`[ws] ignoring background completion for ${backgroundId} from unexpected client ${clientId}`);
      return;
    }

    clearTimeout(entry.timer);
    this.remoteBackgroundCommands.delete(backgroundId);
    backgroundCommandMonitor.reportCompletion({
      sessionId: entry.sessionId,
      terminalId: `${entry.nodeId}:background`,
      command: entry.command,
      exitCode: typeof payload?.exitCode === "number" ? payload.exitCode : null,
      output: typeof payload?.output === "string" && payload.output.trim() ? payload.output : "(no output)",
      durationMs: Date.now() - entry.startedAt,
    });
  }

  /** Drop background reservations for a node that went away. */
  private dropRemoteBackgroundCommandsForClient(clientId: string): void {
    for (const [backgroundId, entry] of [...this.remoteBackgroundCommands]) {
      // Runs before the node is removed from `fsNodes`, so the mapping is live.
      if (this.fsNodes.get(entry.nodeId)?.clientId !== clientId) continue;
      clearTimeout(entry.timer);
      this.remoteBackgroundCommands.delete(backgroundId);
      console.warn(
        `[ws] node ${entry.nodeId} disconnected while running "${entry.command.slice(0, 80)}" — ` +
          "its completion will never be reported",
      );
    }
  }

  /**
   * Send a provider operation request to a remote node and wait for the response.
   * Used by RemoteCliProvider to proxy session lifecycle and turn operations.
   */
  proxyProviderOp<T = unknown>(nodeId: string, op: string, params: Record<string, unknown>, timeoutMs = 60_000): Promise<T> {
    const node = this.fsNodes.get(nodeId);
    if (!node) return Promise.reject(new Error(`Unknown node: ${nodeId}`));
    if (node.isGateway) return Promise.reject(new Error("Use local provider for gateway node"));
    // Agent-execution ops run the CLI agent on the remote node with full device
    // access, so they must be gated behind the "agent" capability just like any
    // other privileged operation. Without a grant they must be denied outright
    // rather than proxied (otherwise an unconfigured node is fully accessible).
    if (isAgentProviderOp(op)) {
      const denied = this.permissionDeniedError(nodeId, "agent");
      if (denied) return Promise.reject(denied);
    }
    const client = this.clients.get(node.clientId);
    if (!client || !this.hasAuthority(client) || client.ws.readyState !== 1) {
      return Promise.reject(new Error(`Node ${nodeId} is not connected`));
    }
    const requestId = nanoid();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pendingProviderOps.delete(requestId);
        reject(new Error(`Provider operation '${op}' timed out on node ${nodeId}`));
      }, timeoutMs);
      this.pendingProviderOps.set(requestId, { resolve: resolve as (v: unknown) => void, reject, timer, clientId: client.id });
      this.send(client.ws, {
        type: "provider.op-request" as WsEvent["type"],
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { requestId, op, ...params },
      });
    });
  }

  get clientCount() {
    return this.clients.size;
  }

  private send(ws: WebSocket, event: WsEvent) {
    ws.send(JSON.stringify(event));
  }

  private sendNodeRegistrySnapshot(ws: WebSocket) {
    this.send(ws, {
      type: "node.registry",
      sessionId: "",
      timestamp: new Date().toISOString(),
      payload: this.nodeStates.getSnapshot(),
    });
  }

  private broadcastNodeUpdate(node: NodeState) {
    this.broadcastAll({
      type: "node.updated",
      sessionId: "",
      timestamp: new Date().toISOString(),
      payload: node,
    });
  }

  /** Merge DB-persisted node permissions with the live in-memory registry. */
  private buildNodePermissionSnapshot(): NodeWithPermissions[] {
    const dbNodes = this.nodePermissions.listNodePermissions();
    const live = this.nodeStates.listNodes();
    const liveById = new Map(live.map((n) => [n.id, n]));
    const nodesMap = new Map<string, NodeWithPermissions>();

    for (const n of dbNodes) {
      const liveState = liveById.get(n.nodeId);
      nodesMap.set(n.nodeId, {
        id: n.nodeId,
        name: n.name ?? liveState?.name ?? n.nodeId,
        platform: (n.platform ?? liveState?.platform ?? "linux") as NodePlatform,
        role: (n.role ?? liveState?.role ?? "remote") as NodeRole,
        lifecycle: liveState?.lifecycle ?? "disconnected",
        protocolVersion: liveState?.protocolVersion ?? NODE_PROTOCOL_VERSION,
        capabilities: liveState?.capabilities ?? EMPTY_CAPABILITIES,
        connectedAt: liveState?.connectedAt ?? n.lastSeenAt,
        lastSeenAt: liveState?.lastSeenAt ?? n.lastSeenAt,
        firstSeenAt: n.firstSeenAt,
        permissions: n.permissions as Record<NodeCapability, boolean>,
      });
    }
    // Defensively include live nodes that aren't persisted yet (rare).
    for (const s of live) {
      if (nodesMap.has(s.id)) continue;
      nodesMap.set(s.id, {
        ...s,
        permissions: this.nodePermissions.getPermissions(s.id) as Record<NodeCapability, boolean>,
      });
    }
    return [...nodesMap.values()].sort((a, b) => {
      if (a.lifecycle !== b.lifecycle) return a.lifecycle === "ready" ? -1 : 1;
      return b.lastSeenAt.localeCompare(a.lastSeenAt);
    });
  }

  /** Broadcast the current permissions snapshot to all connected clients. */
  private broadcastNodePermissions() {
    this.broadcastAll({
      type: "nodes.permissions",
      sessionId: "",
      timestamp: new Date().toISOString(),
      payload: { nodes: this.buildNodePermissionSnapshot() },
    });
  }

  // A dropped node connection otherwise leaves proxyProviderOp() waiting on
  // its own timeout (up to 30+ minutes for a running turn) before the gateway
  // notices the remote session died, wedging the chat session as "processing"
  // in the meantime. Reject those callers immediately instead.
  private rejectPendingProviderOpsForClient(clientId: string) {
    for (const [requestId, pending] of this.pendingNodeUpdates) {
      if (pending.clientId !== clientId) continue;
      clearTimeout(pending.timer);
      this.pendingNodeUpdates.delete(requestId);
      pending.reject(new Error("Update status is unknown: node disconnected. Check the node version before retrying."));
    }
    for (const [requestId, pending] of this.pendingProviderOps) {
      if (pending.clientId !== clientId) continue;
      clearTimeout(pending.timer);
      this.pendingProviderOps.delete(requestId);
      pending.reject(new Error("Node disconnected"));
    }
  }

  private broadcastDisconnectedNodes(clientId: string) {
    const removed = this.nodeStates.removeNodesByClientId(clientId);
    for (const node of removed) {
      this.onNodeDisconnected?.(node.id);
      this.broadcastAll({
        type: "node.disconnected",
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { nodeId: node.id, node },
      });
    }
  }

  stop() {
    this.messenger.stop();
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
    this.wss?.close();
  }
}
