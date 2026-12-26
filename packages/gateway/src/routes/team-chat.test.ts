import { eq } from "drizzle-orm";
import { messages } from "../db/schema.js";
import { MobilePushService } from "../services/mobile-push.js";
import { SessionStateService } from "../services/session-state.js";
import { __chatTestUtils, getPersonaChatRuntime } from "./chat.js";
import { EventEmitter } from "node:events";
import { beforeEach, afterEach, describe, it, expect, vi } from "vitest";
import { createServer } from "../server.js";
import { loadConfig } from "../config.js";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { UserService } from "../services/users.js";
import { SessionService } from "../services/sessions.js";
import { ThreadService } from "../services/threads.js";
import { TeamChatService } from "../services/team-chat.js";
import { ProviderRegistry } from "../providers/registry.js";
import { ToolRegistry } from "../tools/registry.js";
import { signAuthToken } from "../security/http-auth.js";
import { personaAgentProfileSchema } from "@jait/shared";
import type { CliProviderAdapter, ProviderEvent, ProviderSession, StartSessionOptions } from "../providers/contracts.js";

// Keep notification summaries out of the provider calls used to verify persona sessions.
vi.mock(import("../services/chat-notification.js"), async (importOriginal) => ({
  ...await importOriginal(),
  generateChatNotificationDetail: async () => null,
}));

class TeamProvider implements CliProviderAdapter {
  readonly id = "codex" as const;
  readonly info = { id: this.id, name: "Test", description: "Test", available: true, modes: ["full-access", "supervised"] as ("full-access" | "supervised")[] };
  beforeSend?: () => void;
  approvalForPrompt?: string;
  progressContent?: string;
  replyContent = "Work checked and ready.";
  private events = new EventEmitter();
  startSession = vi.fn(async (options: StartSessionOptions): Promise<ProviderSession> => ({
    id: "provider-" + options.threadId, providerId: this.id, threadId: options.threadId,
    status: "running", runtimeMode: options.mode, startedAt: new Date().toISOString(),
  }));
  sendTurn = vi.fn(async (sessionId: string, _content: string) => {
    this.beforeSend?.();
    setTimeout(() => {
      if (this.approvalForPrompt && _content.includes(this.approvalForPrompt)) {
        this.events.emit("event", { type: "tool.approval-required", sessionId, tool: "write", args: {}, requestId: "provider-approval" });
      }
      if (this.progressContent) this.events.emit("event", { type: "message", sessionId, role: "assistant", content: this.progressContent });
      if (this.replyContent) this.events.emit("event", { type: "token", sessionId, content: this.replyContent });
      this.events.emit("event", { type: "turn.completed", sessionId });
    }, 0);
  });
  stopSession = vi.fn(async () => {});
  interruptTurn = vi.fn(async () => {});
  checkAvailability = async () => true;
  respondToApproval = vi.fn(async (_sessionId: string, _requestId: string, _approved: boolean) => {});
  onEvent(handler: (event: ProviderEvent) => void) {
    this.events.on("event", handler); return () => this.events.off("event", handler);
  }
}

describe("team room routes and work chat integration", () => {
  let opened: Awaited<ReturnType<typeof openDatabase>>;
  let app: Awaited<ReturnType<typeof createServer>>;
  let users: UserService;
  let sessions: SessionService;
  let user: ReturnType<UserService["createUser"]>;
  let headers: { authorization: string };
  let provider: TeamProvider;
  const sendPush = vi.fn<MobilePushService["sendChatCompleted"]>();
  let registry: ToolRegistry;
  let roomId: string;
  const config = { ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent", nodeEnv: "test" };

  beforeEach(async () => {
    opened = await openDatabase(":memory:"); migrateDatabase(opened.sqlite);
    users = new UserService(opened.db); sessions = new SessionService(opened.db);
    user = users.createUser("Jakob", "test-password");
    headers = { authorization: "Bearer " + await signAuthToken(user, config.jwtSecret) };
    const profiles = new ThreadService(opened.db);
    for (const id of ["Scrum", "Developer", "QA"]) profiles.savePersonaAgent(user.id, personaAgentProfileSchema.parse({
      id, name: id, persona: "Persona for " + id, role: id, reportsToId: id === "Scrum" ? null : "Scrum",
      avatar: "Nova", providerId: "codex", model: "saved-model", requiresApproval: true, paused: false,
      repositoryIds: [], skillIds: [], allowedTools: [], schedule: { kind: "adaptive", rules: "" },
      notificationChannels: [], notificationEvents: [],
    }));
    provider = new TeamProvider();
    const providers = new ProviderRegistry(); providers.register(provider);
    registry = new ToolRegistry();
    const mobilePush = new MobilePushService(opened.db, null);
    sendPush.mockReset();
    sendPush.mockImplementation(async () => 0);
    mobilePush.sendChatCompleted = sendPush;
    app = await createServer(config, { db: opened.db, userService: users, sessionService: sessions,
      threadService: profiles, providerRegistry: providers, toolRegistry: registry, mobilePush, sessionState: new SessionStateService(opened.db) });
    await app.ready();
    const created = await app.inject({ method: "POST", url: "/api/team-rooms", headers, payload: { agentId: "Developer", sourceSessionId: sessions.create({ userId: user.id, projectPath: "/tmp" }).id } });
    expect(created.statusCode).toBe(200); roomId = created.json().room.id;
  });
  afterEach(async () => { await app.close(); opened.sqlite.close(); });
  const snapshot = async () => (await app.inject({ method: "GET", url: "/api/team-rooms/" + roomId, headers })).json();

  it("shows a halted delivery until Resume agents starts its provider turn", async () => {
    expect((await app.inject({ method: "POST", url: "/api/agent-control/halt", headers })).statusCode).toBe(200);
    const queued = await app.inject({
      method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Check the task", clientKey: "halted-delivery", recipientIds: ["Developer"] },
    });
    expect(queued.statusCode).toBe(201);
    const [delivery] = (await snapshot()).deliveries;
    expect(delivery.status).toBe("queued");
    expect(provider.startSession).not.toHaveBeenCalled();
    const runtimeUrl = "/api/threads/" + delivery.sessionId + "/runtime";
    const runtime = async () => (await app.inject({ method: "GET", url: runtimeUrl, headers })).json();
    expect(await runtime()).toMatchObject({ running: false, state: "halted" });
    const profiles = async () => (await app.inject({ method: "GET", url: "/api/persona-agents", headers })).json().agents;
    expect(await profiles()).toContainEqual(expect.objectContaining({ id: "Developer", activeTasks: 0, liveState: "halted" }));

    const threads = new ThreadService(opened.db);
    const onRunning = vi.fn(() => threads.getRuntime(threads.getById(delivery.sessionId)!));
    provider.beforeSend = onRunning;
    expect((await app.inject({ method: "POST", url: "/api/agent-control/resume", headers })).statusCode).toBe(200);
    await vi.waitFor(async () => {
      expect((await snapshot()).deliveries[0].status).toBe("completed");
    });
    expect(onRunning).toHaveReturnedWith(expect.objectContaining({ running: true, state: "running" }));
    expect(provider.startSession).toHaveBeenCalledOnce();
    expect(provider.sendTurn).toHaveBeenCalledOnce();
    expect(await runtime()).toMatchObject({ running: false, state: "completed" });
  });

  it("opens the same saved agent chat across requests and scopes it to its owner", async () => {
    const url = "/api/persona-agents/Developer/chat";
    const open = () => app.inject({ method: "POST", url, headers });
    const [first, second] = await Promise.all([open(), open()]);
    expect(first.statusCode, first.body).toBe(200);
    expect(second.statusCode).toBe(200);
    const { sessionId } = first.json();
    expect(second.json()).toEqual(first.json());
    expect(sessions.getById(sessionId, user.id)).toMatchObject({ name: "Chat with Developer", projectId: null });
    expect(new ThreadService(opened.db).getPersonaAgent("Developer", user.id)).toMatchObject({ chatSessionId: sessionId });
    const outsider = users.createUser("Other user", "test-password");
    const outsiderHeaders = { authorization: "Bearer " + await signAuthToken(outsider, config.jwtSecret) };
    expect((await app.inject({ method: "POST", url, headers: outsiderHeaders })).statusCode).toBe(404);
    sessions.archive(sessionId, user.id);
    const reopened = await open();
    expect(reopened.statusCode).toBe(200);
    expect(reopened.json().sessionId).not.toBe(sessionId);
  });


  it("paginates messages in insertion order and limits historical deliveries", async () => {
    const insertMessage = opened.sqlite.prepare("INSERT INTO team_room_messages (id, room_id, client_key, data) VALUES (?, ?, ?, ?)");
    const insertDelivery = opened.sqlite.prepare("INSERT INTO team_room_deliveries (id, room_id, message_id, agent_id, session_id, status) VALUES (?, ?, ?, ?, ?, ?)");
    for (let i = 0; i < 23; i++) {
      const id = `message-${i}`;
      insertMessage.run(id, roomId, id, JSON.stringify({ id, roomId, content: id }));
      insertDelivery.run(`delivery-${i}`, roomId, id, "Developer", `session-${i}`, i === 0 ? "running" : "completed");
    }
    const getPage = async (query: string) => (await app.inject({ method: "GET", url: `/api/team-rooms/${roomId}?${query}`, headers })).json();
    const latest = await getPage("limit=10");
    expect(latest.messages.map((m: { id: string }) => m.id)).toEqual(Array.from({ length: 10 }, (_, i) => `message-${i + 13}`));
    expect(latest.hasMore).toBe(true);
    expect(latest.deliveries).toHaveLength(11);
    const middle = await getPage("limit=10&before=message-13");
    expect(middle.messages.map((m: { id: string }) => m.id)).toEqual(Array.from({ length: 10 }, (_, i) => `message-${i + 3}`));
    expect(middle.hasMore).toBe(true);
    const oldest = await getPage("limit=10&before=message-3");
    expect(oldest.messages.map((m: { id: string }) => m.id)).toEqual(["message-0", "message-1", "message-2"]);
    expect(oldest.hasMore).toBe(false);
    expect((await snapshot()).messages).toHaveLength(23);
  });

  it("creates named chats, validates owned members, and returns only selected agents", async () => {
    const create = (name: string, memberIds: string[]) => app.inject({ method: "POST", url: "/api/team-rooms", headers, payload: { name, memberIds } });
    const first = await create("Implementation", ["Developer", "QA"]);
    const second = await create("Review", ["Developer"]);
    expect(first.statusCode, first.body).toBe(200); expect(second.statusCode).toBe(200);
    expect(first.json().room.id).not.toBe(second.json().room.id);
    const snapshot = await app.inject({ method: "GET", url: "/api/team-rooms/" + second.json().room.id, headers });
    expect(snapshot.json().members.map((agent: { id: string }) => agent.id)).toEqual(["Developer"]);
    expect((await create("Invalid", ["missing"])).statusCode).toBe(400);
    expect((await create("Empty", [])).statusCode).toBe(400);
    expect((await app.inject({ method: "POST", url: "/api/team-rooms", payload: { name: "No auth", memberIds: ["Developer"] } })).statusCode).toBe(401);
  });

  it("refuses hierarchy rooms for solo agents and deletes team chats on request", async () => {
    const profiles = new ThreadService(opened.db);
    profiles.savePersonaAgent(user.id, personaAgentProfileSchema.parse({
      id: "Solo", name: "Solo", persona: "Works alone.", avatar: "Nova", providerId: "codex",
      repositoryIds: [], skillIds: [], allowedTools: [], requiresApproval: true, paused: false,
      schedule: { kind: "adaptive", rules: "" }, notificationChannels: [], notificationEvents: [],
    }));
    const solo = await app.inject({ method: "POST", url: "/api/team-rooms", headers, payload: { agentId: "Solo" } });
    expect(solo.statusCode).toBe(400);
    expect(solo.json().error).toContain("single saved agent");

    const created = await app.inject({ method: "POST", url: "/api/team-rooms", headers, payload: { name: "Temporary", memberIds: ["Developer"] } });
    expect(created.statusCode).toBe(200);
    const temporaryId = created.json().room.id;
    expect((await app.inject({ method: "DELETE", url: "/api/team-rooms/" + temporaryId, headers })).statusCode).toBe(204);
    expect((await app.inject({ method: "GET", url: "/api/team-rooms/" + temporaryId, headers })).statusCode).toBe(404);
    expect((await app.inject({ method: "DELETE", url: "/api/team-rooms/" + temporaryId, headers })).statusCode).toBe(404);
    const outsider = users.createUser("Room outsider", "test-password");
    const outsiderHeaders = { authorization: "Bearer " + await signAuthToken(outsider, config.jwtSecret) };
    const foreign = await app.inject({ method: "DELETE", url: "/api/team-rooms/" + roomId, headers: outsiderHeaders });
    expect(foreign.statusCode).toBe(404);
  });

  it("automatically addresses role-matched team messages with shared-composer attachments", async () => {
    const response = await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Developer, implement the fix", clientKey: "automatic", attachments: [{ name: "notes.txt", mimeType: "text/plain", data: "bm90ZXM=" }] } });
    expect(response.statusCode).toBe(201);
    expect(response.json().message.recipientIds).toEqual(["Developer"]);
    expect(response.json().message.attachments[0].name).toBe("notes.txt");
  });

  it("selects an owned persona per ordinary-chat turn and snapshots attribution across edits and switches", async () => {
    const session = sessions.create({ userId: user.id, name: "Mixed identities" });
    const send = (id: string) => app.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: "Check this", personaAgentId: id, provider: "jait", model: "wrong-model", runtimeMode: "supervised" } });
    const response = await send("Developer");
    expect(response.statusCode).toBe(200);
    expect(response.body).toContain('"persona":{"id":"Developer"');
    expect(provider.startSession.mock.calls[0]?.[0]).toMatchObject({ model: "saved-model", mode: "full-access" });
    expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("Persona for Developer");
    await send("Developer");
    expect(provider.startSession).toHaveBeenCalledTimes(1);
    await send("QA");
    expect(provider.startSession).toHaveBeenCalledTimes(2);
    expect(provider.sendTurn.mock.calls[2]?.[1]).toContain("Persona for QA");
    const profiles = new ThreadService(opened.db);
    const saved = personaAgentProfileSchema.parse(profiles.getPersonaAgent("QA", user.id));
    profiles.savePersonaAgent(user.id, { ...saved, name: "Renamed QA", persona: "New QA instructions" });
    await send("QA");
    expect(provider.startSession).toHaveBeenCalledTimes(3);
    expect(provider.sendTurn.mock.calls[3]?.[1]).toContain("New QA instructions");
    const rows = opened.db.select().from(messages).where(eq(messages.sessionId, session.id)).all();
    const assistantSnapshots = rows.filter(row => row.role === "assistant").map(row => JSON.parse(row.persona!));
    expect(assistantSnapshots.map(item => item.name)).toEqual(["Developer", "Developer", "QA", "Renamed QA"]);
    const history = await app.inject({ method: "GET", url: `/api/sessions/${session.id}/messages?limit=50`, headers });
    expect(history.json().messages.filter((item: {role: string}) => item.role === "assistant").map((item: {persona: {name: string}}) => item.persona.name)).toEqual(["Developer", "Developer", "QA", "Renamed QA"]);
    expect(getPersonaChatRuntime(user.id, "QA")).toEqual({ count: 0, state: "idle" });
    await app.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: "Back to ordinary assistant", personaAgentId: null, provider: "codex", model: "saved-model", runtimeMode: "supervised" } });
    expect(provider.startSession).toHaveBeenCalledTimes(4);
    expect(provider.sendTurn.mock.calls[4]?.[1]).not.toContain("New QA instructions");
    expect(JSON.parse(sessions.getById(session.id, user.id)!.metadata!).chatPersonaAgentId).toBeNull();
  });

  it("runs a saved persona autonomously and declines provider approvals without a chat card", async () => {
    const session = sessions.create({ userId: user.id, name: "Agent approval" });
    provider.approvalForPrompt = "Check approval handling";
    const response = await app.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: provider.approvalForPrompt, personaAgentId: "Developer", runtimeMode: "supervised" } });

    expect(response.statusCode).toBe(200);
    expect(provider.startSession.mock.calls[0]?.[0]).toMatchObject({ mode: "full-access" });
    expect(provider.respondToApproval).toHaveBeenCalledWith("provider-" + session.id, "provider-approval", false);
    expect(response.body).not.toContain('"type":"approval_required"');
  });

  it("rejects foreign, missing and paused personas before starting execution", async () => {
    const session = sessions.create({ userId: user.id, name: "Validation" });
    const profiles = new ThreadService(opened.db);
    const saved = personaAgentProfileSchema.parse(profiles.getPersonaAgent("Developer", user.id));
    profiles.savePersonaAgent(user.id, { ...saved, paused: true });
    const other = users.createUser("other-persona-user", "test-password");
    profiles.savePersonaAgent(other.id, { ...saved, id: "Foreign", reportsToId: null });
    for (const [personaAgentId, status] of [["Developer", 409], ["Foreign", 404], ["Missing", 404], [123, 400]] as const) {
      const response = await app.inject({ method: "POST", url: "/api/chat", headers,
        payload: { sessionId: session.id, content: "Do work", personaAgentId } });
      expect(response.statusCode).toBe(status);
    }
    expect(provider.startSession).not.toHaveBeenCalled();
    expect(opened.db.select().from(messages).where(eq(messages.sessionId, session.id)).all()).toHaveLength(0);
  });

  it("keeps otherwise identical queued requests addressed to different personas separate", async () => {
    const session = sessions.create({ userId: user.id, name: "Queue" });
    const state = new SessionStateService(opened.db);
    __chatTestUtils.activeStreams.add(session.id);
    try {
      for (const personaAgentId of ["Developer", "QA"]) {
        const response = await app.inject({ method: "POST", url: "/api/chat", headers,
          payload: { sessionId: session.id, content: "Same queued request", personaAgentId } });
        expect(response.statusCode).toBe(202);
      }
      const queue = state.get(session.id, ["queued_messages"])["queued_messages"] as Array<{personaAgentId: string}>;
      expect(queue.map(item => item.personaAgentId)).toEqual(["Developer", "QA"]);
      state.set(session.id, { queued_messages: null });
    } finally { __chatTestUtils.activeStreams.delete(session.id); }

  });

  it("resumes the selected persona after restart and attributes owned live runtime", async () => {
    const session = sessions.create({ userId: user.id, name: "Interrupted persona work" });
    const state = new SessionStateService(opened.db);
    state.set(session.id, { "chat.activeTurn": {
      turnId: "persona-turn-before-outage", startedAt: new Date().toISOString(), mode: "agent", responseStyle: "normal",
      personaAgentId: "QA", provider: "codex", runtimeMode: "supervised", model: "wrong-model",
    } });
    provider.beforeSend = () => {
      expect(getPersonaChatRuntime(user.id, "QA")).toEqual({ count: 1, state: "running" });
      expect(getPersonaChatRuntime("foreign-owner", "QA")).toEqual({ count: 0, state: "idle" });
      expect(getPersonaChatRuntime(user.id, "Developer")).toEqual({ count: 0, state: "idle" });
      expect((state.get(session.id, ["chat.activeTurn"])["chat.activeTurn"] as {personaAgentId: string}).personaAgentId).toBe("QA");
    };
    await expect((app as typeof app & { recoverInterruptedChatTurns: () => Promise<number> }).recoverInterruptedChatTurns()).resolves.toBe(1);
    await vi.waitFor(() => expect(provider.sendTurn).toHaveBeenCalledOnce());
    await vi.waitFor(() => expect(getPersonaChatRuntime(user.id, "QA")).toEqual({ count: 0, state: "idle" }));
    expect(provider.startSession.mock.calls[0]?.[0]).toMatchObject({ model: "saved-model", mode: "full-access" });
    expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("Persona for QA");
    expect(opened.db.select().from(messages).where(eq(messages.sessionId, session.id)).all().filter(row => row.role === "assistant" && row.persona).map(row => JSON.parse(row.persona!).id)).toEqual(["QA"]);
  });

  it("dispatches through thread routes with identity and autonomous execution without creating empty chats", async () => {
    const response = await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Check this ticket", recipientIds: ["Developer"], clientKey: "ticket" } });
    expect(response.statusCode).toBe(201);
    await vi.waitFor(async () => expect((await snapshot()).deliveries[0]?.status).toBe("completed"), { timeout: 10_000 });
    expect(provider.startSession.mock.calls[0]?.[0]).toMatchObject({ model: "saved-model", mode: "full-access" });
    expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("Persona for Developer");
    expect(provider.sendTurn.mock.calls[0]?.[1]).toContain("team.chat");
    const state = await snapshot();
    expect(state.messages.at(-1)).toMatchObject({ kind: "result", content: "Work checked and ready.", sender: { kind: "agent", id: "Developer" } });
    const workId = state.deliveries[0].sessionId;
    expect(state.messages.at(-1).workThreadId).toBe(workId);
    expect(state.deliveries[0]).toMatchObject({ threadId: workId, threadStatus: "completed" });
    expect(sessions.getById(workId)).toBeUndefined();
    // Finishing agent work sends no automatic notification; agents write to
    // the user explicitly with user.notify into their direct chat.
    expect(sendPush).not.toHaveBeenCalled();
    // Repeating the request creates neither a second message nor work session.
    await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Check this ticket", recipientIds: ["Developer"], clientKey: "ticket" } });
    expect(provider.startSession).toHaveBeenCalledTimes(1);
    // A later handoff to the same conversation must surface its own result.
    await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Retest the change", recipientIds: ["Developer"], targetSessionId: workId, clientKey: "retest" } });
    await vi.waitFor(async () => expect((await snapshot()).deliveries.at(-1)?.status).toBe("completed"), { timeout: 10_000 });
    expect((await snapshot()).messages.filter((message: { kind: string }) => message.kind === "result")).toHaveLength(2);
  });

  it("keeps team follow-ups out of the source chat unless a reply is requested there", async () => {
    const source = sessions.create({ userId: user.id, name: "Project chat" });
    const started = await app.inject({ method: "POST", url: `/api/team-rooms/${roomId}/messages`, headers,
      payload: { content: "Review the changes", recipientIds: ["Developer"], clientKey: "review" } });
    expect(started.statusCode).toBe(201);
    await vi.waitFor(async () => expect((await snapshot()).deliveries[0]?.status).toBe("completed"));
    const threadId = (await snapshot()).deliveries[0].threadId;
    const tool = registry.get("team.chat")!;
    const context = { userId: user.id, sessionId: source.id, projectRoot: process.cwd(), runtimeMode: "full-access" as const };
    const question = { action: "send", roomId, kind: "question", recipientIds: ["Developer"], targetSessionId: threadId };
    provider.replyContent = "The checks passed.";
    const followUp = await tool.execute({ ...question, content: "Did the checks pass?" }, { ...context, actionId: "team-question" });
    expect(followUp.ok).toBe(true);
    await vi.waitFor(async () => expect((await snapshot()).deliveries.at(-1)?.status).toBe("completed"));
    expect((await snapshot()).messages).toContainEqual(expect.objectContaining({ kind: "result", content: "The checks passed." }));
    const sourceHistory = await app.inject({ method: "GET", url: `/api/sessions/${source.id}/messages`, headers });
    expect(sourceHistory.statusCode).toBe(200);
    expect(sourceHistory.json().messages).toEqual([]);

    provider.replyContent = "Only approval remains.";
    const invitation = await tool.execute({ ...question, content: "What remains?", replyInSourceChat: true }, { ...context, actionId: "chat-question" });
    expect(invitation.ok).toBe(true);
    await vi.waitFor(async () => {
      const history = await app.inject({ method: "GET", url: `/api/sessions/${source.id}/messages`, headers });
      expect(history.json().messages).toEqual([expect.objectContaining({
        role: "assistant", content: "Only approval remains.",
        persona: expect.objectContaining({ id: "Developer", name: "Developer", avatar: "Nova", sourceThreadId: threadId }),
      })]);
    }, { timeout: 10_000 });
    expect(provider.sendTurn).toHaveBeenCalledTimes(3);
    expect(provider.startSession).toHaveBeenCalledTimes(1);
    expect(sessions.getById(threadId)).toBeUndefined();
  });

  it("runs independent tasks for a busy member and stops only the selected thread's queued work", async () => {
    provider.sendTurn.mockImplementation(async () => {});
    await app.inject({ method: "POST", url: `/api/team-rooms/${roomId}/messages`, headers,
      payload: { content: "Bounded task", recipientIds: ["Developer", "QA", "Scrum"], clientKey: "queue-interrupt" } });
    await vi.waitFor(() => expect(provider.sendTurn).toHaveBeenCalledTimes(3));
    const first = await snapshot();
    const active = first.deliveries.find((item: { agentId: string }) => item.agentId === "Developer");
    await app.inject({ method: "POST", url: `/api/team-rooms/${roomId}/messages`, headers,
      payload: { content: "Independent task", recipientIds: ["Developer"], clientKey: "independent" } });
    await vi.waitFor(() => expect(provider.sendTurn).toHaveBeenCalledTimes(4));
    await app.inject({ method: "POST", url: `/api/team-rooms/${roomId}/messages`, headers,
      payload: { content: "Continue first task", recipientIds: ["Developer"], targetSessionId: active.sessionId,
        clientKey: "thread-queue" } });
    const initial = await snapshot();
    const queued = initial.deliveries.find((item: { status: string }) => item.status === "queued");
    expect(queued).toBeDefined();
    expect(queued.sessionId).toBe(active.sessionId);
    const independent = initial.deliveries.find((item: { agentId: string; sessionId: string; status: string }) =>
      item.agentId === "Developer" && item.sessionId !== active.sessionId && item.status === "running");
    expect(independent).toBeDefined();
    expect(provider.sendTurn).toHaveBeenCalledTimes(4);
    // A hung running delivery must not prevent queued cancellation. Suppress
    // the pump to prove the stop route itself finalizes the queued row.
    const pump = vi.spyOn(TeamChatService.prototype, "pump").mockResolvedValue(undefined);
    const result = await app.inject({ method: "POST", url: `/api/threads/${active.sessionId}/interrupt`, headers });
    expect(result.statusCode).toBe(200);
    await vi.waitFor(async () => expect((await snapshot()).deliveries.find((item: { id: string }) => item.id === queued.id)?.status).toBe("cancelled"));
    const stopped = await snapshot();
    expect(stopped.deliveries.find((item: { id: string }) => item.id === independent.id)?.status).toBe("running");
    expect(stopped.deliveries).toHaveLength(initial.deliveries.length);
    expect(stopped.messages.some((message: { id: string }) => message.id === queued.messageId)).toBe(true);
    expect(stopped.messages.some((message: { kind: string; parentMessageId?: string }) => message.kind === "result" && message.parentMessageId === queued.messageId)).toBe(false);
    pump.mockRestore();
  });

  it("reports the latest answer after opening progress and fails empty completions", async () => {
    provider.progressContent = "I'll begin checking the ticket.";
    await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Check ticket", recipientIds: ["Developer"], clientKey: "latest-answer" } });
    await vi.waitFor(async () => expect((await snapshot()).deliveries[0]?.status).toBe("completed"), { timeout: 10_000 });
    expect((await snapshot()).messages.at(-1).content).toBe("Work checked and ready.");

    provider.progressContent = undefined;
    provider.replyContent = "";
    await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Check empty completion", recipientIds: ["Developer"], clientKey: "empty-answer" } });
    await vi.waitFor(async () => expect((await snapshot()).deliveries.find((item: {agentId: string; status: string; error?: string}) =>
      item.agentId === "Developer" && item.status === "failed")?.error).toContain("without an answer"), { timeout: 10_000 });
    // Recovery launches the manager too; await its terminal state before teardown.
    await vi.waitFor(async () => expect((await snapshot()).deliveries.every((item: {status: string}) =>
      !["queued", "running"].includes(item.status))).toBe(true), { timeout: 10_000 });
  });

  it("continues a thread that completed without an answer instead of failing the handoff", async () => {
    provider.replyContent = "";
    let turns = 0;
    provider.beforeSend = () => { turns++; if (turns >= 2) provider.replyContent = "Continued and finished."; };
    await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Check the ticket", recipientIds: ["Developer"], clientKey: "empty-then-continue" } });
    await vi.waitFor(async () => expect((await snapshot()).deliveries[0]?.status).toBe("completed"), { timeout: 10_000 });
    expect(provider.sendTurn.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect((await snapshot()).messages.at(-1).content).toBe("Continued and finished.");
  });

  it("re-dispatches the same turn after a busy provider fault instead of failing the handoff", async () => {
    provider.sendTurn.mockRejectedValueOnce(new Error("A turn is already in progress for this Jait session."));
    await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Check the ticket", recipientIds: ["Developer"], clientKey: "busy-then-ok" } });
    await vi.waitFor(async () => expect((await snapshot()).deliveries[0]?.status).toBe("completed"), { timeout: 10_000 });
    expect(provider.sendTurn.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect((await snapshot()).messages.at(-1)).toMatchObject({ kind: "result", content: "Work checked and ready." });
    expect((await snapshot()).deliveries.some((item: { status: string }) => item.status === "failed")).toBe(false);
  });

  it("relays as the actual named normal chat and rejects empty or foreign-chat messages", async () => {
    const source = sessions.create({ userId: user.id, name: "Developer Chat" });
    const tool = registry.get("team.chat")!;
    const context = { userId: user.id, sessionId: source.id, projectRoot: process.cwd(), actionId: "relay" };
    expect((await tool.execute({ action: "send", roomId, content: "Use the board", recipientIds: [] }, context)).ok).toBe(true);
    const state = await snapshot();
    expect(state.messages[0]).toMatchObject({ content: "Use the board", sender: { kind: "chat", name: "Developer Chat", avatar: null, sourceSessionId: source.id } });
    expect((await tool.execute({ action: "send", roomId, content: "" }, context)).ok).toBe(false);
    const privateChat = sessions.create({ userId: "another-user" });
    expect((await tool.execute({ action: "send", roomId, content: "Spoof" }, { ...context, sessionId: privateChat.id })).ok).toBe(false);
  });

  it("requires authentication and enforces room ownership and recipients", async () => {
    expect((await app.inject({ method: "GET", url: "/api/team-rooms" })).statusCode).toBe(401);
    const other = users.createUser("Other", "test-password");
    const otherHeaders = { authorization: "Bearer " + await signAuthToken(other, config.jwtSecret) };
    expect((await app.inject({ method: "GET", url: "/api/team-rooms/" + roomId, headers: otherHeaders })).statusCode).toBe(404);
    const bad = await app.inject({ method: "POST", url: "/api/team-rooms/" + roomId + "/messages", headers,
      payload: { content: "Bad target", clientKey: "invalid", recipientIds: ["foreign-agent"] } });
    expect(bad.statusCode).toBe(400);
    expect((await snapshot()).deliveries).toHaveLength(0);
  });
});
