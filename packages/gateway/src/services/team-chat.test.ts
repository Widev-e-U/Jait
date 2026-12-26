import { beforeEach, afterEach, describe, it, expect, vi } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { eq } from "drizzle-orm";
import { messages } from "../db/schema.js";
import { ThreadService } from "./threads.js";
import { SessionService } from "./sessions.js";
import { SessionStateService } from "./session-state.js";
import { UserNotifications } from "./user-notifications.js";
import { readTeamWork, teamRoot, TeamChatService, isHarnessFailure, isRetryableDispatchFailure, rankTeamRecipients } from "./team-chat.js";
import { createUserNotifyTool, threadCompletionNotificationId } from "../tools/user-notify-tool.js";
import { createTeamChatTool } from "../tools/team-chat-tools.js";
import { personaAgentProfileSchema, type TeamSender, type TeamRoom } from "@jait/shared";

import * as uuidIds from "../db/uuidv7.js";
import * as systemOne from "./system-one.js";

const owner = "owner";
const profile = (id: string, reportsToId: string | null = null) => personaAgentProfileSchema.parse({
  id, name: id, reportsToId, persona: "Handle " + id + " work.", avatar: "Nova", providerId: "codex",
  repositoryIds: [], skillIds: [], allowedTools: [], requiresApproval: true, paused: false,
  schedule: { kind: "adaptive", rules: "" }, notificationChannels: [], notificationEvents: [],
});
const human: TeamSender = { kind: "user", id: owner, name: "Jakob", avatar: null };
const sender = (id: string): TeamSender => ({ kind: "agent", id, name: id, avatar: "Nova" });
describe("persistent team coordination", () => {
  let opened: Awaited<ReturnType<typeof openDatabase>>;
  let profiles: ThreadService;
  let sessions: SessionService;
  let service: TeamChatService;
  let room: TeamRoom;
  let databaseClosed = false;
  beforeEach(async () => {
    databaseClosed = false;
    opened = await openDatabase(":memory:"); migrateDatabase(opened.sqlite);
    profiles = new ThreadService(opened.db); sessions = new SessionService(opened.db);
    profiles.savePersonaAgent(owner, profile("Scrum"));
    profiles.savePersonaAgent(owner, profile("Developer", "Scrum"));
    profiles.savePersonaAgent(owner, profile("QA", "Scrum"));
    profiles.savePersonaAgent(owner, profile("Research"));
    service = new TeamChatService(opened.db, sessions, profiles);
    room = service.ensureRoom(owner, "Developer");
  });
  afterEach(() => { vi.restoreAllMocks(); service.close(); if (!databaseClosed) opened.sqlite.close(); });
  const post = (content: string, key: string, recipientIds?: string[]) => service.post(owner, room.id, { content, clientKey: key, sender: human, recipientIds });

  it("keeps unbound team assignments out of the first configured repository", () => {
    vi.stubEnv("JAIT_AGENT_AUTONOMY", "1");
    const fallback = vi.fn(() => "/unrelated");
    const team = new TeamChatService(opened.db, sessions, profiles, fallback);
    try {
      team.post(owner, room.id, { content: "Prepare brief", clientKey: "brief", sender: human, recipientIds: ["QA"] });
      const id = team.deliveries(owner, room.id)[0]!.sessionId;
      expect(profiles.getById(id)?.workingDirectory).toBeNull();
      expect(profiles.isGeneralTeamWork(id)).toBe(true);
      expect(fallback).not.toHaveBeenCalled();
      const source = sessions.create({ userId: owner, name: "Project", projectPath: "/explicit" });
      const project = team.createRoom(owner, { name: "Project", memberIds: ["Developer", "QA"], sourceSessionId: source.id });
      team.post(owner, project.id, { content: "Test", clientKey: "test", sender: human, recipientIds: ["QA"] });
      const bound = team.deliveries(owner, project.id)[0]!.sessionId;
      expect(profiles.getById(bound)?.workingDirectory).toBe("/explicit");
      expect(profiles.isGeneralWork(bound)).toBe(false);
    } finally { team.close(); vi.unstubAllEnvs(); }
  });

  it("resolves work by either delivery or thread and keeps room access owner-scoped", () => {
    post("Implement fix", "room-resolution", ["Developer"]);
    const [delivery] = service.deliveries(owner, room.id);
    expect(service.roomIdForSession(owner, delivery!.sessionId)).toBe(room.id);
    expect(service.roomIdForSession(owner, "other", delivery!.sessionId)).toBe(room.id);
    expect(service.roomIdForSession("other", delivery!.sessionId)).toBeNull();
    expect(service.roomIdForSession(owner, "unrelated")).toBeNull();
    expect(service.isRoomMember(owner, room.id)).toBe(true);
    expect(service.isRoomMember("other", room.id)).toBe(false);
    expect(service.isRoomMember(owner, "")).toBe(false);
    expect(() => service.threadActivities("other", delivery!.sessionId)).toThrow("Thread not found");
  });

  it("rejects invalid goal updates without changing the saved milestone", () => {
    const update = (criterion: number, ownerId?: string) => service.updateMilestone(owner, room.id,
      { criterion, status: "active", ownerId }, human);
    expect(() => update(0)).toThrow("no active team goal");
    const initial = service.setGoal(owner, room.id, "Review", ["Verify build"], human);
    expect(() => update(1)).toThrow("valid criterion");
    expect(() => update(0, "Research")).toThrow("active member");
    expect(() => service.updateMilestone(owner, room.id, { criterion: 0, status: "met" }, human)).toThrow("evidence");
    expect(() => service.updateMilestone(owner, room.id, { criterion: 0, status: "blocked" }, human)).toThrow("reason");
    expect(service.get(owner, room.id).goal).toEqual(initial.goal);
  });

  it("lists rooms by latest message activity, with creation time for empty rooms", () => {
    const other = service.createRoom(owner, { name: "Review crew", memberIds: ["Developer", "QA"] });
    const message = post("Ship it", "activity-order", []);
    // Pin the latest message far ahead so the order cannot tie with creation times.
    opened.sqlite.prepare("UPDATE team_room_messages SET data = json_set(data, '$.createdAt', ?) WHERE id = ?").run("2999-01-01T00:00:00.000Z", message.id);
    const listed = service.list(owner);
    expect(listed.map(found => found.id)).toEqual([room.id, other.id]);
    expect(listed[0]?.lastActiveAt).toBe("2999-01-01T00:00:00.000Z");
    // A room with no messages falls back to its UUIDv7 creation time.
    const created = Date.parse(listed[1]?.lastActiveAt ?? "");
    expect(created).toBeGreaterThan(0);
    expect(created).toBeLessThan(Date.parse("2999-01-01T00:00:00.000Z"));
  });

  it("ignores legacy approval flags when opening a saved agent's direct chat", () => {
    opened.sqlite.prepare("UPDATE persona_agents SET data = json_set(data, '$.requiresApproval', 1) WHERE id = ?").run("Developer");
    expect(profiles.getPersonaAgent("Developer", owner)?.requiresApproval).toBe(false);
    const state = new SessionStateService(opened.db);
    const chat = service.openProfileChat(owner, "Developer")!;

    expect(state.get(chat.id)["chat.providerRuntimeMode"]).toBe("full-access");
  });

  it("saves and queues an owned thread update once per notification ID", async () => {
    const thread = profiles.create({ userId: owner, personaAgentId: "Developer", providerId: "codex", title: "Briefing" });
    const id = threadCompletionNotificationId(thread.id, "start");
    const notifications = new UserNotifications(opened.db);
    const tool = createUserNotifyTool({
      destination: () => ({ threadId: thread.id, completionId: id, link: `/threads?threadId=${thread.id}`, agent: profile("Developer") }),
      deliverToChat(userId, agentId, notificationId, content, sourceThreadId) {
        const delivered = service.deliverProfileMessage(userId, agentId, notificationId, content, sourceThreadId);
        return delivered && { sessionId: delivered.session.id, content: delivered.content };
      },
      publish: (userId, notification) => notifications.publish(userId, notification),
    });
    const context = { sessionId: thread.id, actionId: "call", userId: owner, projectRoot: "/project", requestedBy: "mcp-client" };
    const content = "Zwei Punkte für heute.\nDie Unterlagen sind fertig.";
    expect(service.deliverThreadBriefing("other", thread.id, id, content)).toBeUndefined();
    const sent = await tool.execute({ completion: true, message: content }, context);
    const chat = service.openProfileChat(owner, "Developer")!;
    const link = `/chat?sessionId=${chat.id}`;
    expect(sent).toMatchObject({ ok: true, data: { id, destinationLinks: [{ href: link }] } });
    await tool.execute({ completion: true, message: "Retry with different text" }, { ...context, actionId: "retry" });
    // A plain (non-completion) update from the same running thread also lands
    // in the direct chat; finishing the thread itself never pushes.
    await tool.execute({ message: "Zwischenstand: Unterlagen fast fertig." }, { ...context, actionId: "progress" });
    const rows = opened.db.select().from(messages).where(eq(messages.sessionId, chat.id)).all();
    expect(rows).toHaveLength(2);
    expect(rows.map(row => row.content)).toEqual(expect.arrayContaining([content, "Zwischenstand: Unterlagen fast fertig."]));
    const completionRow = rows.find(row => row.content === content)!;
    expect(completionRow).toMatchObject({ role: "assistant", content });
    expect(JSON.parse(completionRow.persona!)).toMatchObject({ id: "Developer", avatar: "Nova", sourceThreadId: thread.id });
    expect(notifications.list(owner).map(entry => entry.notification)).toEqual([
      expect.objectContaining({ link, body: "Zwischenstand: Unterlagen fast fertig." }),
      expect.objectContaining({ id, link, body: content, agentId: "Developer" }),
    ]);
    expect(notifications.list("other")).toEqual([]);
  });

  it("treats profile chats as direct conversations that never create team rooms", () => {
    const chat = service.openProfileChat(owner, "Developer")!;
    expect(service.isDirectProfileChat(owner, chat.id)).toBe(true);
    const context = service.context(owner, chat.id)!;
    expect(context).toContain("never creates a team chat");
    expect(context).toContain("Do not introduce yourself by name");
    expect(context).toContain("only when the user asks who you are");
    expect(context).not.toContain("creates the hierarchy room");
    expect(context).toContain("user.notify");
    expect(service.findRoom(owner, "Developer")!.id).toBe(room.id);
    // A solo agent's work thread gets direct-chat update guidance, not team instructions.
    const soloThread = profiles.create({ userId: owner, personaAgentId: "Research", providerId: "codex", title: "Solo work" });
    expect(service.hierarchyMemberCount(owner, "Research")).toBe(1);
    const soloContext = service.context(owner, soloThread.id)!;
    expect(soloContext).toContain("no team chat to create");
    expect(soloContext).toContain("Do not introduce yourself by name");
    expect(soloContext).toContain("user.notify");
    expect(soloContext).not.toContain("team.chat");
  });

  it("delivers a direct message to a solo agent's profile chat without a room", async () => {
    const dispatched: Array<{ sessionId: string; prompt: string }> = [];
    service.setDirectChatDispatcher(async (_userId, _agent, sessionId, prompt) => { dispatched.push({ sessionId, prompt }); });
    const delivered = await service.deliverDirectChat(owner, "Research", "Please check the migration notes.");
    const chat = service.openProfileChat(owner, "Research")!;
    expect(delivered).toMatchObject({ sessionId: chat.id });
    expect(dispatched).toHaveLength(1);
    expect(dispatched[0]!.prompt).toContain("Please check the migration notes.");
    expect(service.findRoom(owner, "Research")).toBeUndefined();
    profiles.savePersonaAgent(owner, { ...profile("Research"), paused: true });
    expect(await service.deliverDirectChat(owner, "Research", "Still there?")).toBeUndefined();
  });

  it("deletes a team room with its history once no delivery is pending", () => {
    const selected = service.createRoom(owner, { name: "Throwaway", memberIds: ["Developer", "QA"] });
    service.post(owner, selected.id, { content: "Work", clientKey: "delete-room-work", sender: human, recipientIds: ["Developer"] });
    expect(() => service.deleteRoom(owner, selected.id)).toThrow(/queued or running/);
    opened.sqlite.prepare("UPDATE team_room_deliveries SET status = 'completed' WHERE room_id = ?").run(selected.id);
    expect(service.deleteRoom(owner, selected.id).id).toBe(selected.id);
    expect(service.list(owner).map(found => found.id)).not.toContain(selected.id);
    expect(() => service.history(owner, selected.id)).toThrow("not found");
    expect(() => service.deleteRoom("other", selected.id)).toThrow("not found");
  });

  it("runs independent tasks for the same agent concurrently while queuing same-thread follow-ups", async () => {
    const members = Array.from({ length: 7 }, (_, i) => "Worker" + i);
    for (const id of members) profiles.savePersonaAgent(owner, profile(id));
    const selected = service.createRoom(owner, { name: "All workers", memberIds: members });
    const releases: Array<() => void> = [];
    const dispatch = vi.fn((_delivery: unknown, _agent: unknown, _prompt: string) => new Promise<{ content: string }>(resolve => {
      releases.push(() => resolve({ content: "Done" }));
    }));
    service.setDispatcher(dispatch);
    try {
      service.post(owner, selected.id, { content: "Work", clientKey: "all", sender: human, recipientIds: members });
      const firstThread = service.deliveries(owner, selected.id).find(d => d.agentId === members[0])!.sessionId;
      service.post(owner, selected.id, { content: "Independent task", clientKey: "independent", sender: human, recipientIds: [members[0]!] });
      expect(dispatch).toHaveBeenCalledTimes(8);
      service.post(owner, selected.id, { content: "Follow up", clientKey: "follow-up", sender: human,
        recipientIds: [members[0]!], targetSessionId: firstThread });
      expect(dispatch).toHaveBeenCalledTimes(8);
      expect(service.deliveries(owner, selected.id).filter(d => d.status === "running")).toHaveLength(8);
      expect(service.deliveries(owner, selected.id).filter(d => d.status === "queued")).toHaveLength(1);
      // Multiple continuations stay in FIFO order without blocking the independent task.
      service.post(owner, selected.id, { content: "Second follow up", clientKey: "follow-up-2", sender: human,
        recipientIds: [members[0]!], targetSessionId: firstThread });
      expect(dispatch).toHaveBeenCalledTimes(8);
      releases[0]!();
      await vi.waitFor(() => expect(dispatch).toHaveBeenCalledTimes(9));
      expect(dispatch.mock.calls.at(-1)?.[2]).toBe("Follow up");
      expect(service.deliveries(owner, selected.id).filter(d => d.status === "queued")).toHaveLength(1);
      releases[8]!();
      await vi.waitFor(() => expect(dispatch).toHaveBeenCalledTimes(10));
      expect(dispatch.mock.calls.at(-1)?.[2]).toBe("Second follow up");
      expect(service.deliveries(owner, selected.id).filter(d => d.status === "queued")).toHaveLength(0);
    } finally {
      service.close();
      for (const release of releases) release();
      await Promise.resolve();
    }
  });

  it("bounds each agent's independent deliveries and dispatches queued work in FIFO order", async () => {
    vi.stubEnv("JAIT_TEAM_DELIVERY_CONCURRENCY", "2");
    const releases: Array<() => void> = [];
    const dispatch = vi.fn((_delivery: unknown, _agent: unknown, _prompt: string) => new Promise<{ content: string }>(resolve => {
      releases.push(() => resolve({ content: "Done" }));
    }));
    service.setDispatcher(dispatch);
    try {
      for (let i = 0; i < 4; i++) post(`Task ${i}`, `cap-${i}`, ["Developer"]);
      expect(dispatch).toHaveBeenCalledTimes(2);
      const running = service.deliveries(owner, room.id).filter(d => d.status === "running");
      expect(running).toHaveLength(2);
      expect(service.list(owner).find(item => item.id === room.id)?.runningWorkIds?.sort()).toEqual(running.map(d => d.sessionId).sort());
      expect(service.deliveries(owner, room.id).filter(d => d.status === "queued")).toHaveLength(2);
      releases[0]!();
      await vi.waitFor(() => expect(dispatch).toHaveBeenCalledTimes(3));
      expect(dispatch.mock.calls[2]?.[2]).toBe("Task 2");
      releases[1]!();
      await vi.waitFor(() => expect(dispatch).toHaveBeenCalledTimes(4));
      expect(dispatch.mock.calls[3]?.[2]).toBe("Task 3");
    } finally {
      service.close();
      for (const release of releases) release();
      await Promise.resolve();
      vi.unstubAllEnvs();
    }
  });

  it("parks infrastructure blockers without sending the same broken environment to a manager", async () => {
    const dispatch = vi.fn(async () => { throw new Error("Execution blocked: Required executable unavailable persisted after two retries."); });
    service.setDispatcher(dispatch);
    post("Implement fix", "blocked-env", ["Developer"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[0]?.status).toBe("blocked"));
    expect(dispatch).toHaveBeenCalledTimes(1);
    expect(service.history(owner, room.id).filter(message => message.kind === "review")).toHaveLength(0);
    expect(service.history(owner, room.id).some(message => message.kind === "blocked")).toBe(true);
    service.close();
    const reopened = new TeamChatService(opened.db, sessions, profiles);
    expect(reopened.deliveries(owner, room.id)[0]?.status).toBe("blocked");
    reopened.close();
  });

  it("persists multiple chats with independent selected membership and histories", () => {
    const first = service.createRoom(owner, { name: "Implementation", memberIds: ["Developer", "Research"] });
    const second = service.createRoom(owner, { name: "Review", memberIds: ["Developer", "QA"] });
    expect(first.id).not.toBe(second.id);
    expect(service.list(owner).map(room => room.id)).toEqual(expect.arrayContaining([room.id, first.id, second.id]));
    expect(service.ensureRoom(owner, "Developer").id).toBe(room.id);
    expect(service.roomMembers(owner, first.id).map(agent => agent.id).sort()).toEqual(["Developer", "Research"]);
    service.post(owner, first.id, { content: "Investigate", clientKey: "same-key", sender: human, recipientIds: [] });
    service.post(owner, second.id, { content: "Review", clientKey: "same-key", sender: human, recipientIds: [] });
    expect(service.history(owner, first.id).map(message => message.content)).toEqual(["Investigate"]);
    expect(service.history(owner, second.id).map(message => message.content)).toEqual(["Review"]);
    profiles.savePersonaAgent(owner, profile("Research", "Scrum"));
    expect(service.roomMembers(owner, first.id).map(agent => agent.id)).toContain("Research");
    expect(service.roomMembers(owner, second.id).map(agent => agent.id)).not.toContain("Research");
    const reopened = new TeamChatService(opened.db, sessions, profiles);
    expect(reopened.get(owner, first.id).memberIds).toEqual(["Developer", "Research"]);
    reopened.close();
  });

  it("rejects foreign members and handoffs outside a room's selected membership", async () => {
    profiles.savePersonaAgent("other", profile("Foreign"));
    expect(() => service.createRoom(owner, { name: "", memberIds: ["QA"] })).toThrow();
    expect(() => service.createRoom(owner, { name: "Empty", memberIds: [] })).toThrow();
    expect(() => service.createRoom(owner, { name: "Foreign", memberIds: ["Foreign"] })).toThrow();
    const selected = service.createRoom(owner, { name: "Selected", memberIds: ["Developer", "Research", "Research"] });
    expect(selected.memberIds).toEqual(["Developer", "Research"]);
    expect(() => service.get("other", selected.id)).toThrow();
    expect(service.list("other")).toEqual([]);
    expect(() => service.post(owner, selected.id, { content: "QA review", clientKey: "outside", sender: human, recipientIds: ["QA"] })).toThrow(/members/);
    expect(() => service.post(owner, selected.id, { content: "Joining", clientKey: "sender", sender: sender("Scrum") })).toThrow(/member/);
    const routed = await service.postRouted(owner, selected.id, { content: "Research this", clientKey: "routing", sender: human });
    expect(routed.recipientIds).toEqual(["Research"]);
    const delivery = service.deliveries(owner, selected.id)[0]!;
    expect(service.context(owner, delivery.sessionId)).not.toContain("Your manager: Scrum");
    expect(service.context(owner, delivery.sessionId)).toContain(selected.id);
  });

  it("updates one milestone with owner, evidence and revision without replacing the goal", () => {
    service.setGoal(owner, room.id, "Ship", ["Implementation", "Review"], human);
    const initial = service.get(owner, room.id).goal!;
    expect(initial.revision).toBe(1);
    expect(initial.milestones).toHaveLength(2);
    expect(initial.milestones?.[0]).toMatchObject({ criterion: 0, status: "pending", ownerId: "Scrum" });

    const active = service.updateMilestone(owner, room.id, {
      criterion: 0, status: "active", ownerId: "Developer", evidence: ["Started"], expectedRevision: 1,
    }, sender("Scrum"));
    expect(active.goal?.milestones?.[0]).toMatchObject({
      status: "active", ownerId: "Developer", assignedBy: "Scrum", evidence: ["Started"],
    });

    const met = service.updateMilestone(owner, room.id, {
      criterion: 0, status: "met", evidence: ["Tests pass"], expectedRevision: 1,
    }, sender("Scrum"));
    expect(met.goal?.revision).toBe(1);
    expect(met.goal?.milestones?.[0]).toMatchObject({
      status: "met", evidence: ["Started", "Tests pass"],
    });
    expect(met.goal?.evidence?.[0]).toBe("Tests pass");
    expect(() => service.updateMilestone(owner, room.id, {
      criterion: 1, status: "active", expectedRevision: 0,
    }, sender("Scrum"))).toThrow(/changed/);
  });

  it("lets an owner report evidence but requires a manager to mark a milestone met", () => {
    service.setGoal(owner, room.id, "Ship", ["Implementation"], human);
    expect(() => service.updateMilestone(owner, room.id, {
      criterion: 0, status: "active",
    }, sender("Research"))).toThrow(/member/);
    service.updateMilestone(owner, room.id, {
      criterion: 0, status: "active", ownerId: "Developer", evidence: ["Started"],
    }, sender("Scrum"));
    const developer = { ...sender("Developer"), sourceSessionId: undefined };
    expect(() => service.updateMilestone(owner, room.id, {
      criterion: 0, status: "met", evidence: ["My work is done"],
    }, developer)).toThrow(/manager above/);

    const blocked = service.updateMilestone(owner, room.id, {
      criterion: 0, status: "blocked", evidence: ["CI is unavailable"],
    }, developer);
    expect(blocked.goal?.milestones?.[0]).toMatchObject({
      status: "blocked", evidence: ["Started", "CI is unavailable"],
    });

    const met = service.updateMilestone(owner, room.id, {
      criterion: 0, status: "met", evidence: ["CI is green"],
    }, sender("Scrum"));
    expect(met.goal?.milestones?.[0]?.status).toBe("met");
    expect(met.goal?.status).toBe("active");
  });

  it("wakes the manager on a milestone status change without duplicating the same wakeup", () => {
    service.setGoal(owner, room.id, "Ship", ["Implementation"], human);
    service.updateMilestone(owner, room.id, { criterion: 0, status: "active", ownerId: "Developer", evidence: ["Started"] }, sender("Scrum"));
    post("Implement", "milestone-cascade", ["Developer"]);
    const work = service.deliveries(owner, room.id).find(delivery => delivery.agentId === "Developer")!;
    const worker = { ...sender("Developer"), sourceSessionId: work.sessionId };

    service.updateMilestone(owner, room.id, { criterion: 0, status: "blocked", evidence: ["CI is unavailable"] }, worker);
    expect(service.deliveries(owner, room.id).filter(delivery => delivery.agentId === "Scrum")).toHaveLength(1);
    const progress = service.history(owner, room.id).find(message => message.coordinationEvent?.kind === "progress")!;
    expect(progress.content).toContain("milestone #1");
    expect(progress.content).toContain("CI is unavailable");
    expect(progress.recipientIds).toEqual(["Scrum"]);

    // Same status is an evidence-only update: no second interrupt.
    service.updateMilestone(owner, room.id, { criterion: 0, status: "blocked", evidence: ["Still unavailable"] }, worker);
    expect(service.deliveries(owner, room.id).filter(delivery => delivery.agentId === "Scrum")).toHaveLength(1);

    service.updateMilestone(owner, room.id, { criterion: 0, status: "active", evidence: ["CI is back"] }, worker);
    expect(service.deliveries(owner, room.id).filter(delivery => delivery.agentId === "Scrum")).toHaveLength(2);
  });

  it("gives each agent the goal chain and its inherited milestone from the manager", () => {
    service.setGoal(owner, room.id, "Ship the provider", ["Provider branch", "Independent review"], human);
    service.updateMilestone(owner, room.id, { criterion: 0, status: "active", ownerId: "Developer" }, sender("Scrum"));
    post("Implement the provider branch", "goal-chain", ["Developer"]);
    const work = service.deliveries(owner, room.id).find(delivery => delivery.agentId === "Developer")!;
    const context = service.context(owner, work.sessionId)!;
    expect(context).toContain("Goal chain (the user is the root): User -> Scrum -> Developer.");
    expect(context).toContain("Your manager: Scrum");
    expect(context).toContain("Your milestone(s): #1 Provider branch [active, owner Developer]");
    expect(context).toContain("treat your manager's goal as your goal");
    expect(context).toContain("revision 1");
  });

  it("cascades the same goal through the Captain hierarchy without the user relaying it", () => {
    profiles.savePersonaAgent(owner, profile("Captain Standup"));
    profiles.savePersonaAgent(owner, profile("Sir Push-a-Lot", "Captain Standup"));
    profiles.savePersonaAgent(owner, profile("Lady Merge-a-Lot", "Sir Push-a-Lot"));
    const captainRoom = service.ensureRoom(owner, "Lady Merge-a-Lot");
    service.setGoal(owner, captainRoom.id, "Ship the release", ["Branch is merged"], human);
    service.updateMilestone(owner, captainRoom.id, {
      criterion: 0, status: "active", ownerId: "Sir Push-a-Lot",
    }, sender("Captain Standup"));
    service.post(owner, captainRoom.id, { content: "Coordinate the merge", clientKey: "captain-lead",
      sender: human, recipientIds: ["Sir Push-a-Lot"] });
    const leadWork = service.deliveries(owner, captainRoom.id).find(delivery => delivery.agentId === "Sir Push-a-Lot")!;
    const leadContext = service.context(owner, leadWork.sessionId)!;
    expect(leadContext).toContain("Goal chain (the user is the root): User -> Captain Standup -> Sir Push-a-Lot.");
    expect(leadContext).toContain("Your milestone(s): #1 Branch is merged [active, owner Sir Push-a-Lot]");

    service.updateMilestone(owner, captainRoom.id, {
      criterion: 0, status: "active", ownerId: "Lady Merge-a-Lot",
    }, sender("Sir Push-a-Lot"));
    service.post(owner, captainRoom.id, { content: "Merge the branch", clientKey: "lead-worker",
      sender: human, recipientIds: ["Lady Merge-a-Lot"] });
    const workerWork = service.deliveries(owner, captainRoom.id).find(delivery => delivery.agentId === "Lady Merge-a-Lot")!;
    const workerContext = service.context(owner, workerWork.sessionId)!;
    expect(workerContext).toContain("Goal chain (the user is the root): User -> Captain Standup -> Sir Push-a-Lot -> Lady Merge-a-Lot.");
    expect(workerContext).toContain("Your manager: Sir Push-a-Lot");
    expect(workerContext).toContain("Your milestone(s): #1 Branch is merged [active, owner Lady Merge-a-Lot]");
    expect(workerContext).toContain("The goal you inherit from your manager: #1 Branch is merged [active, owner Lady Merge-a-Lot]");
  });

  it("marks every milestone met when the coordinator closes the goal with evidence", () => {
    service.setGoal(owner, room.id, "Ship", ["Implementation", "Review"], human);
    service.completeGoal(owner, room.id, ["PR opened", "Review passed"], human);
    const goal = service.get(owner, room.id).goal!;
    expect(goal.status).toBe("completed");
    expect(goal.milestones?.map(milestone => milestone.status)).toEqual(["met", "met"]);
    expect(goal.milestones?.map(milestone => milestone.evidence.at(-1))).toEqual(["PR opened", "Review passed"]);
  });

  it("keeps manager handoffs conversational while delivering the full review instructions", async () => {
    service.setGoal(owner, room.id, "Ship", ["PR merged"], human);
    const evidence = "Tests pass; PR not merged. See the evidence in the task thread.";
    const dispatcher = vi.fn(async (_delivery, agent, _prompt: string) => ({ content: agent.id === "Developer" ? evidence : "I'll check the PR." }));
    service.setDispatcher(dispatcher);
    post("Implement", "conversational-worker", ["Developer"]);
    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(2));
    const review = service.history(owner, room.id).find(message => message.coordinationEvent?.kind === "completion")!;
    expect(review.content).toBe("Hey @Scrum, could you check my task update?");
    expect(review.content).not.toContain(evidence);
    expect(review.workThreadId).toBe(service.deliveries(owner, room.id)[0]!.sessionId);
    expect(dispatcher.mock.calls[1]?.[2]).toContain("Verify the reported outcome");
    expect(dispatcher.mock.calls[1]?.[2]).toContain(evidence);
    expect(service.get(owner, room.id).goal?.status).toBe("active");
  });

  it("asks the manager to open the next goal when the finished task has none", async () => {
    service.setGoal(owner, room.id, "Ship the old sprint", ["Ship it"], human);
    service.completeGoal(owner, room.id, ["Shipped"], human);
    const dispatcher = vi.fn(async (_delivery, agent) => ({
      content: agent.id === "Developer" ? "Provider branch is green." : "I will set the goal.",
    }));
    service.setDispatcher(dispatcher);
    post("Implement the provider branch", "no-active-goal", ["Developer"]);
    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(2));
    const review = service.history(owner, room.id).find(message => message.coordinationEvent?.kind === "completion")!;
    expect(review.recipientIds).toEqual(["Scrum"]);
    expect(review.content).toContain("the team goal is completed");
    expect(review.content).toContain("team.chat action=goal");
    expect(dispatcher.mock.calls[1]?.[2]).toContain("If no active goal covers this work");
    // The wakeup asks for a goal; it never closes the finished one on the worker's behalf.
    expect(service.get(owner, room.id).goal?.status).toBe("completed");
  });

  it("wakes the manager once for the same finished task without an active goal", async () => {
    service.setGoal(owner, room.id, "Ship the old sprint", ["Ship it"], human);
    service.completeGoal(owner, room.id, ["Shipped"], human);
    const dispatcher = vi.fn(async (_delivery, agent) => ({
      content: agent.id === "Developer" ? "Provider branch is green." : "I will set the goal.",
    }));
    service.setDispatcher(dispatcher);
    post("Implement the provider branch", "repeated-outcome", ["Developer"]);
    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(2));
    const work = service.deliveries(owner, room.id).find(delivery => delivery.agentId === "Developer")!;
    for (const key of ["repeat-verification-a", "repeat-verification-b"]) {
      service.post(owner, room.id, { sender: { ...sender("Developer"), sourceSessionId: work.sessionId },
        kind: "verification", content: "Still green", clientKey: key, recipientIds: [] });
    }
    expect(service.history(owner, room.id).filter(message => message.coordinationEvent?.kind === "completion")).toHaveLength(1);
  });

  it("keeps detailed final reports in the task thread without claiming success in the room", async () => {
    const report = "## Findings\\n" + "Tests could not run; the change remains unverified. ".repeat(30);
    service.setDispatcher(async () => ({ content: report }));
    post("Investigate", "detailed-report", ["QA"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[0]?.status).toBe("completed"));
    const result = service.history(owner, room.id).find(message => message.kind === "result")!;
    expect(result.content).toBe("I've left a detailed update in my task thread. Please check it for the outcome and next steps.");
    expect(result.workThreadId).toBe(service.deliveries(owner, room.id)[0]!.sessionId);
    expect(result.content).not.toContain("Findings");
    expect(result.content).not.toContain("done");
    expect(result.content).not.toContain("pass");
  });

  it("keeps recovery evidence in the receiving thread rather than the team request", async () => {
    const dispatcher = vi.fn(async (_delivery, agent, _prompt: string) => {
      if (agent.id === "Developer") throw new Error("Runtime missing: bun");
      return { content: "I'll check the runtime." };
    });
    service.setDispatcher(dispatcher);
    post("Run the checks", "conversational-recovery", ["Developer"]);
    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(2));
    const review = service.history(owner, room.id).find(message => message.coordinationEvent?.kind === "recovery")!;
    expect(review.content).toBe("Hey @Scrum, I'm blocked on this task. Can you help me unblock it?");
    expect(review.workThreadId).toBe(service.deliveries(owner, room.id)[0]!.sessionId);
    expect(dispatcher.mock.calls[1]?.[2]).toContain("Runtime missing: bun");
    expect(dispatcher.mock.calls[1]?.[2]).toContain("Run the checks");
    expect(dispatcher.mock.calls[1]?.[2]).toContain("Inspect the existing thread before reassigning");
  });

  it("does not create a team room when a direct agent chat reads its context", () => {
    const roomCount = () => service.list(owner).length;
    const before = roomCount();
    // A solo agent's direct chat is not a team chat: no room and no team instructions.
    const solo = service.context(owner, "", profile("Research"))!;
    expect(solo).toContain("You are Research.");
    expect(solo).not.toContain("team.chat");
    expect(solo).toContain("Stay quiet by default");
    expect(service.findRoom(owner, "Research")).toBeUndefined();
    // A hierarchy without a room still learns its members; team.chat creates the room on first send.
    profiles.savePersonaAgent(owner, profile("Analyst", "Research"));
    const lead = service.context(owner, "", profile("Research"))!;
    expect(lead).toContain("Team room: not created yet");
    expect(lead).toContain('"id":"Analyst"');
    expect(roomCount()).toBe(before);
    expect(service.context(owner, "", profile("Developer", "Scrum"))).toContain("Team room: " + room.id);
  });

  it("leaves plain-language rules to the general agent prompt, keeping only team addressing", () => {
    const teamContext = service.context(owner, "", profile("Developer", "Scrum"))!;
    expect(teamContext).not.toContain("human teammate speaking");
    expect(teamContext).not.toContain("1–3 short");
    expect(teamContext).not.toContain("in plain language");
    expect(teamContext).toContain("@display name in the text and their listed ID in recipientIds");
    expect(teamContext).toContain("post your room update with team.chat");
    expect(teamContext).toContain("Skip routine progress");
  });

  it("requires root coordinators and intermediate managers to verify completion", () => {
    profiles.savePersonaAgent(owner, profile("Junior", "Developer"));
    const rootContext = service.context(owner, "", profile("Scrum"))!;
    const managerContext = service.context(owner, "", profile("Developer", "Scrum"))!;
    const juniorContext = service.context(owner, "", profile("Junior", "Developer"))!;
    expect(rootContext).toContain("Leadership completion check:");
    expect(managerContext).toContain("Leadership completion check:");
    expect(managerContext).toContain("team.chat action=milestone");
    expect(managerContext).toContain("Only the room coordinator");
    expect(juniorContext).not.toContain("Leadership completion check:");
  });

  it("derives leadership from current reporting lines rather than names or personas", () => {
    expect(service.context(owner, "", profile("Developer", "Scrum"))).not.toContain("Leadership completion check:");
    profiles.savePersonaAgent(owner, profile("Junior", "Developer"));
    expect(service.context(owner, "", profile("Developer", "Scrum"))).toContain("Leadership completion check:");
    profiles.savePersonaAgent(owner, profile("Junior", "QA"));
    expect(service.context(owner, "", profile("Developer", "Scrum"))).not.toContain("Leadership completion check:");
    expect(service.context(owner, "", profile("QA", "Scrum"))).toContain("Leadership completion check:");
  });

  it("queues one completion review for a worker outcome and reuses the manager thread", () => {
    service.setGoal(owner, room.id, "Ship", ["Acceptance passes"], human);
    post("Coordinate delivery", "manager-start", ["Scrum"]);
    const managerThread = service.deliveries(owner, room.id)[0]!.sessionId;
    post("Implement", "worker-start", ["Developer"]);
    const worker = service.deliveries(owner, room.id)[1]!;
    const outcome = { sender: { ...sender("Developer"), sourceSessionId: worker.sessionId },
      kind: "result" as const, content: "Local tests pass; PR still missing.", recipientIds: [],
      clientKey: "worker-outcome", workSessionId: worker.sessionId };
    service.post(owner, room.id, outcome);
    service.post(owner, room.id, outcome);
    const checks = service.history(owner, room.id).filter(message => message.coordinationEvent?.kind === "completion");
    expect(checks).toHaveLength(1);
    expect(checks[0]!.recipientIds).toEqual(["Scrum"]);
    expect(checks[0]!.targetSessionId).toBe(managerThread);
    expect(service.deliveries(owner, room.id)).toHaveLength(3);
    expect(service.get(owner, room.id).goal?.status).toBe("active");
  });

  it("checks deep outcomes once per delivery without bypassing ordinary handoff limits", () => {
    service.setGoal(owner, room.id, "Ship", ["Acceptance passes"], human);
    let parent = post("Implement", "deep-worker", ["Developer"]);
    const delivery = service.deliveries(owner, room.id)[0]!;
    for (let depth = 1; depth < 33; depth++) parent = service.post(owner, room.id, {
      content: "Progress " + depth, clientKey: "progress-" + depth, sender: sender("Developer"),
      recipientIds: [], parentMessageId: parent.id,
    });
    const outcome = service.post(owner, room.id, {
      sender: { ...sender("Developer"), sourceSessionId: delivery.sessionId }, kind: "result",
      content: "Tests pass", clientKey: "deep-result", recipientIds: [], parentMessageId: parent.id,
    });
    service.post(owner, room.id, {
      sender: { ...sender("Developer"), sourceSessionId: delivery.sessionId }, kind: "verification",
      content: "More evidence", clientKey: "deep-verify", recipientIds: [], parentMessageId: outcome.id,
    });
    const reviews = service.history(owner, room.id).filter(message => message.kind === "review");
    expect(reviews).toHaveLength(1);
    expect(reviews[0]).toMatchObject({ parentMessageId: outcome.id, depth: 0,
      coordinationEvent: { kind: "completion", deliveryId: delivery.id } });
    expect(() => service.post(owner, room.id, { sender: sender("Developer"), kind: "assignment",
      content: "Another handoff", recipientIds: ["QA"], parentMessageId: outcome.id, clientKey: "still-bounded" })).toThrow("Handoff limit");
  });

  it("reconciles an outcome committed before its completion event after restart", async () => {
    service.setGoal(owner, room.id, "Ship", ["Acceptance passes"], human);
    post("Implement", "crash-worker", ["Developer"]);
    const delivery = service.deliveries(owner, room.id)[0]!;
    const hook = vi.spyOn(service as unknown as { requestCompletionCheck: () => void }, "requestCompletionCheck").mockImplementation(() => {});
    service.post(owner, room.id, { sender: { ...sender("Developer"), sourceSessionId: delivery.sessionId },
      kind: "result", content: "Tests pass", clientKey: "committed-outcome", recipientIds: [] });
    hook.mockRestore();
    opened.sqlite.prepare("UPDATE team_room_deliveries SET status = 'completed' WHERE id = ?").run(delivery.id);
    service.close();
    const restored = new TeamChatService(opened.db, sessions, profiles);
    try {
      await restored.recover();
      await restored.recover();
      expect(restored.history(owner, room.id).filter(message => message.kind === "review")).toHaveLength(1);
      expect(restored.deliveries(owner, room.id).filter(item => item.agentId === "Scrum")).toHaveLength(1);
      expect(restored.get(owner, room.id).goal?.status).toBe("active");
    } finally { restored.close(); }
  });

  it("recovers a deep failed delivery once after restart without replaying the worker", async () => {
    let parent = post("Start", "deep-failure-root", []);
    for (let depth = 1; depth < 32; depth++) parent = service.post(owner, room.id, {
      content: "Progress", clientKey: "failure-progress-" + depth, sender: sender("Developer"),
      recipientIds: [], parentMessageId: parent.id,
    });
    service.post(owner, room.id, { content: "Implement", clientKey: "deep-failed-work", sender: sender("Scrum"),
      kind: "assignment", recipientIds: ["Developer"], parentMessageId: parent.id });
    const delivery = service.deliveries(owner, room.id)[0]!;
    opened.sqlite.prepare("UPDATE team_room_deliveries SET status = 'failed', error = 'Provider request failed' WHERE id = ?").run(delivery.id);
    service.close();
    const restored = new TeamChatService(opened.db, sessions, profiles);
    try {
      await restored.recover();
      await restored.recover();
      expect(restored.deliveries(owner, room.id).filter(item => item.agentId === "Developer")).toHaveLength(1);
      const reviews = restored.history(owner, room.id).filter(message => message.kind === "review");
      expect(reviews).toHaveLength(1);
      expect(reviews[0]).toMatchObject({ depth: 0, coordinationEvent: { kind: "recovery", deliveryId: delivery.id } });
    } finally { restored.close(); }
  });

  it.each([
    "A turn is already in progress for this Jait session.",
    "Unknown ACP session: 01abc",
    "Provider request failed: tool schema nested too deeply",
    "Individual quota reached. Please upgrade your subscription to increase your limits.",
    "You have hit your usage limit. Try again later.",
    "Session 01abc not found",
    "Remote session 01abc is no longer tracked on device node-1",
    "Previous compaction is still stopping",
  ])("does not ask the same backend to recover a harness failure: %s", async (failure) => {
    const dispatcher = vi.fn(async (_delivery, agent) => {
      if (agent.id === "Developer") throw new Error(failure);
      return { content: "I'll check the failure." };
    });
    service.setDispatcher(dispatcher);
    post("Run the checks", "harness-failure-" + failure.length, ["Developer"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[0]?.status).toBe("failed"));
    // Let any recovery dispatch settle: the manager shares Developer's
    // provider and model, so its review turn would hit the same fault.
    await new Promise(resolve => setTimeout(resolve, 50));
    expect(dispatcher).toHaveBeenCalledTimes(1);
    const history = service.history(owner, room.id);
    expect(history.some(message => message.kind === "review")).toBe(false);
    expect(history.some(message => message.kind === "blocked" && message.content.includes(failure.slice(0, 20)))).toBe(true);
  });

  it("fails a delivery whose room row vanishes instead of leaking its running slot", async () => {
    // Queue the delivery before a dispatcher exists so pump has not claimed it.
    post("Run the checks", "orphaned-delivery", ["Developer"]);
    const delivery = service.deliveries(owner, room.id)[0]!;
    expect(delivery.status).toBe("queued");
    opened.sqlite.prepare("DELETE FROM team_rooms WHERE id = ?").run(room.id);
    service.setDispatcher(vi.fn(async () => ({ content: "done" })));
    await service.pump();
    await new Promise(resolve => setTimeout(resolve, 50));
    const status = (opened.sqlite.prepare("SELECT status FROM team_room_deliveries WHERE id = ?").get(delivery.id) as { status: string }).status;
    expect(status).toBe("failed");
    expect((service as unknown as { running: Set<string> }).running.has(delivery.id)).toBe(false);
  });
  it("classifies stale-session faults as retryable dispatches", () => {
    for (const failure of [
      "A turn is already in progress for this Jait session.",
      "Session 01abc not found",
      "Remote session 01abc is no longer tracked on device node-1",
      "Previous compaction is still stopping",
    ]) {
      expect(isRetryableDispatchFailure(failure), failure).toBe(true);
      expect(isHarnessFailure(failure), failure).toBe(true);
    }
    expect(isRetryableDispatchFailure("The worker reported missing acceptance evidence.")).toBe(false);
  });
  it("does not associate an older outcome with a later turn in a reused thread", async () => {
    service.setGoal(owner, room.id, "Ship", ["Acceptance passes"], human);
    post("Implement", "old-turn", ["Developer"]);
    const first = service.deliveries(owner, room.id)[0]!;
    service.post(owner, room.id, { sender: { ...sender("Developer"), sourceSessionId: first.sessionId },
      kind: "result", content: "First result", clientKey: "first-result", recipientIds: [] });
    service.post(owner, room.id, { sender: human, content: "Continue", clientKey: "new-turn",
      recipientIds: ["Developer"], targetSessionId: first.sessionId });
    const second = service.deliveries(owner, room.id).filter(item => item.agentId === "Developer").at(-1)!;
    service.close();
    const restored = new TeamChatService(opened.db, sessions, profiles);
    try {
      await restored.recover();
      const reviews = restored.history(owner, room.id).filter(message => message.kind === "review");
      expect(reviews).toHaveLength(1);
      expect(reviews[0]).toMatchObject({ coordinationEvent: { deliveryId: first.id } });
      expect(reviews[0]).not.toMatchObject({ coordinationEvent: { deliveryId: second.id } });
    } finally { restored.close(); }
  });

  it.each(["success", "failure"])("does not overwrite a stopped delivery after late %s", async (outcome) => {
    let finish!: () => void;
    const completed = new Promise<void>(resolve => { finish = resolve; });
    service.setDispatcher(async () => { await completed;
      if (outcome === "failure") throw new Error("Late provider error");
      return { content: "Late answer" };
    });
    post("Implement", "stopped-late", ["Developer"]);
    const delivery = service.deliveries(owner, room.id)[0]!;
    opened.sqlite.prepare("UPDATE team_room_deliveries SET status = 'cancelled', error = 'Stopped by user' WHERE id = ?").run(delivery.id);
    finish();
    // Flush the real dispatch continuation and its finally/pump path.
    await completed;
    await new Promise(resolve => setTimeout(resolve, 20));
    expect(service.deliveries(owner, room.id)[0]).toMatchObject({ status: "cancelled", error: "Stopped by user" });
    expect(service.deliveries(owner, room.id)).toHaveLength(1);
    expect(service.history(owner, room.id).filter(message => ["result", "blocked", "review"].includes(message.kind))).toHaveLength(0);
  });

  it("routes outcome verification to an intermediate manager before the root coordinator", () => {
    profiles.savePersonaAgent(owner, profile("Junior", "Developer"));
    service.setGoal(owner, room.id, "Ship", ["Acceptance passes"], human);
    post("Implement", "junior-start", ["Junior"]);
    const worker = service.deliveries(owner, room.id)[0]!;
    service.post(owner, room.id, { sender: { ...sender("Junior"), sourceSessionId: worker.sessionId },
      kind: "verification", content: "Acceptance evidence", recipientIds: [], clientKey: "junior-outcome" });
    expect(service.deliveries(owner, room.id).at(-1)?.agentId).toBe("Developer");
    expect(service.history(owner, room.id).at(-1)?.content).toBe("Hey @Developer, could you check my task update?");
  });

  it("checks final dispatcher results even when the worker does not explicitly post", async () => {
    service.setGoal(owner, room.id, "Ship", ["PR merged"], human);
    const dispatcher = vi.fn(async (_delivery, agent) => ({ content: agent.id === "Developer" ?
      "Tests pass; PR not merged." : "Not yet complete: PR and independent review remain." }));
    service.setDispatcher(dispatcher);
    post("Implement", "dispatcher-worker", ["Developer"]);
    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(service.deliveries(owner, room.id).every(delivery => delivery.status === "completed")).toBe(true));
    expect(service.get(owner, room.id).goal?.status).toBe("active");
    expect(service.history(owner, room.id).filter(message => message.coordinationEvent?.kind === "completion")).toHaveLength(1);
  });

  it("does not route outcome checks outside selected room membership", () => {
    const selected = service.createRoom(owner, { name: "Worker only", memberIds: ["Developer", "QA"] });
    service.setGoal(owner, selected.id, "Ship", ["Tests pass"], human);
    service.post(owner, selected.id, { sender: human, kind: "assignment", content: "Implement",
      recipientIds: ["Developer"], clientKey: "selected-worker" });
    const worker = service.deliveries(owner, selected.id)[0]!;
    service.post(owner, selected.id, { sender: { ...sender("Developer"), sourceSessionId: worker.sessionId },
      kind: "result", content: "Outcome", recipientIds: [], clientKey: "selected-result" });
    expect(service.deliveries(owner, selected.id)).toHaveLength(1);
    expect(service.deliveries(owner, room.id)).toHaveLength(0);
  });

  it("does not wake leaders for untracked claims or paused managers, but reopens a completed goal", () => {
    service.setGoal(owner, room.id, "Ship", ["Acceptance passes"], human);
    service.post(owner, room.id, { sender: sender("Developer"), kind: "result",
      content: "Claim", recipientIds: [], clientKey: "untracked" });
    expect(service.deliveries(owner, room.id)).toHaveLength(0);
    post("Implement", "worker-start", ["Developer"]);
    const worker = service.deliveries(owner, room.id)[0]!;
    profiles.savePersonaAgent(owner, { ...profile("Scrum"), paused: true });
    const outcome = { sender: { ...sender("Developer"), sourceSessionId: worker.sessionId },
      kind: "result" as const, content: "Outcome", recipientIds: [] };
    service.post(owner, room.id, { ...outcome, clientKey: "paused" });
    expect(service.deliveries(owner, room.id)).toHaveLength(1);
    profiles.savePersonaAgent(owner, profile("Scrum"));
    service.completeGoal(owner, room.id, ["User accepted"], human);
    service.post(owner, room.id, { ...outcome, clientKey: "completed" });
    // The finished goal cannot absorb the work, so the parent is asked for the
    // next one instead of staying idle behind a closed goal.
    const request = service.history(owner, room.id).find(message => message.content.includes("the team goal is completed"))!;
    expect(request.recipientIds).toEqual(["Scrum"]);
    expect(request.content).toContain("team.chat action=goal");
    expect(service.get(owner, room.id).goal?.status).toBe("completed");
  });

  it("runs assignments in persona threads without creating ordinary chats", () => {
    post("Implement ticket", "thread-first", ["Developer"]);
    const delivery = service.deliveries(owner, room.id)[0]!;
    const thread = profiles.getById(delivery.sessionId)!;
    expect(thread).toMatchObject({ personaAgentId: "Developer", providerId: "codex" });
    expect(sessions.getById(delivery.sessionId)).toBeUndefined();
    expect(service.sender(owner, thread.id, room.id)).toMatchObject({ kind: "agent", id: "Developer" });
    expect(service.context(owner, thread.id)).toContain("Handle Developer work.");
  });

  it("keeps addressed agent status updates passive", () => {
    service.post(owner, room.id, { content: "Acknowledged", clientKey: "ack",
      sender: sender("Developer"), kind: "discussion", recipientIds: ["Scrum"] });
    expect(service.deliveries(owner, room.id)).toHaveLength(0);
    expect(service.history(owner, room.id)[0]!.recipientIds).toEqual(["Scrum"]);
  });

  it("ranks expertise and explicit names, excluding paused members", () => {
    const members = service.members(owner, room.rootAgentId);
    expect(rankTeamRecipients("Implement a bug fix", members, room.rootAgentId)[0]?.id).toBe("Developer");
    expect(rankTeamRecipients("QA, retest acceptance criteria", members, room.rootAgentId)[0]?.id).toBe("QA");
    expect(rankTeamRecipients("What next?", members, room.rootAgentId, "Developer")[0]?.id).toBe("Developer");
    expect(rankTeamRecipients("QA retest", members.map(member => ({ ...member, paused: member.id === "QA" })), room.rootAgentId).some(item => item.id === "QA")).toBe(false);
  });

  it("routes user messages, persists the chosen recipient and deduplicates retries", async () => {
    const input = { content: "Developer, implement the fix", clientKey: "auto", sender: human,
      attachments: [{ name: "evidence.txt", mimeType: "text/plain", data: "ZXZpZGVuY2U=" }] };
    const first = await service.postRouted(owner, room.id, input);
    expect(first.recipientIds).toEqual(["Developer"]);
    expect(first.attachments).toEqual(input.attachments);
    expect((await service.postRouted(owner, room.id, input)).id).toBe(first.id);
    expect(service.deliveries(owner, room.id)).toHaveLength(1);
    const sessionId = service.deliveries(owner, room.id)[0]!.sessionId;
    const context = service.context(owner, sessionId)!;
    expect(context).toContain("Your manager: Scrum");
    expect(context).toContain('"reportsToId":"Scrum"');
    expect(context).toContain("Escalate blockers");
    expect(context).toContain("evidence.txt");
    expect(context).not.toContain("ZXZpZGVuY2U=");
    expect((await service.postRouted(owner, room.id, { ...input, clientKey: "passive", sender: sender("Developer"), recipientIds: [] })).recipientIds).toEqual([]);
  });

  it("uses configured System One and falls back on failure or invalid recipients", async () => {
    service.setDecisionKeys(() => ({ SYSTEM_ONE_BASE_URL: "http://localhost:9999" }));
    const evaluate = vi.spyOn(systemOne, "evaluateDecision");
    try {
      evaluate.mockResolvedValue({ model: "test", answers: { recipient: { type: "choice", choice: "QA", confidence: 0.92 }, reason: { type: "choice", choice: "expertise" } } });
      expect((await service.postRouted(owner, room.id, { content: "Implement fix", clientKey: "system", sender: human })).recipientIds).toEqual(["QA"]);
      const recorded = service.history(owner, room.id).find(message => message.recipientIds.includes("QA"))!;
      expect(recorded.routingDecision).toMatchObject({ source: "system-one", model: "test", recipientId: "QA", confidence: 0.92, reason: "Role, skills, or persona expertise best match the request." });
      expect(recorded.routingDecision?.candidates.find(member => member.id === "Developer")).toMatchObject({ persona: "Handle Developer work." });
      expect((await service.postRouted(owner, room.id, { content: "Implement fix", clientKey: "system", sender: human })).routingDecision).toEqual(recorded.routingDecision);
      expect(evaluate).toHaveBeenCalledOnce();
      const state = JSON.parse(evaluate.mock.calls[0]![1]);
      expect(state.hierarchy.find((member: { id: string }) => member.id === "Developer")).toMatchObject({ persona: "Handle Developer work.", reportsToId: "Scrum" });
      evaluate.mockResolvedValue({ model: "test", answers: { recipient: { type: "choice", choice: "Research" } } });
      expect((await service.postRouted(owner, room.id, { content: "Implement fix", clientKey: "invalid", sender: human })).recipientIds).toEqual(["Developer"]);
      evaluate.mockRejectedValue(new Error("offline"));
      const fallback = await service.postRouted(owner, room.id, { content: "Implement fix", clientKey: "offline", sender: human });
      expect(fallback.recipientIds).toEqual(["Developer"]);
      expect(fallback.routingDecision).toMatchObject({ source: "fallback", recipientId: "Developer" });
      expect(fallback.routingDecision?.reason).toContain("unavailable");
      expect((await service.postRouted(owner, room.id, { content: "Implement fix", clientKey: "explicit", sender: human, recipientIds: ["Scrum"] })).recipientIds).toEqual(["Scrum"]);
      expect(evaluate).toHaveBeenCalledTimes(3);
    } finally { evaluate.mockRestore(); }
  });

  it("does not write to a closed database when an in-flight delivery finishes", async () => {
    let finish!: () => void;
    service.setDispatcher(async () => { await new Promise<void>(resolve => { finish = resolve; }); return { content: "Done" }; });
    post("Work", "closing", ["Developer"]);
    service.close();
    opened.sqlite.close();
    databaseClosed = true;
    finish();
    await new Promise(resolve => setTimeout(resolve, 10));
    // A late database write would reject unhandled and fail this regression.
  });

  it("reuses one room for the connected hierarchy and follows membership changes", () => {
    expect(service.ensureRoom(owner, "QA").id).toBe(room.id);
    expect(service.members(owner, room.rootAgentId).map(agent => agent.id).sort()).toEqual(["Developer", "QA", "Scrum"]);
    profiles.savePersonaAgent(owner, profile("QA", "Research"));
    expect(service.members(owner, room.rootAgentId).map(agent => agent.id)).not.toContain("QA");
    expect(service.ensureRoom(owner, "QA").id).not.toBe(room.id);
    expect(() => service.get("other", room.id)).toThrow("not found");
    expect(() => service.post(owner, room.id, { content: "Cross team", clientKey: "foreign", sender: human, recipientIds: ["Research"] })).toThrow("Recipients");
  });

  it("persists the neutral source-chat persona and deduplicates retry handoffs", async () => {
    const session = sessions.create({ userId: owner, name: "Developer Chat", projectPath: "/tmp/repo" });
    const tool = createTeamChatTool(service, sessions);
    const context = { sessionId: session.id, userId: owner, actionId: "relay", projectRoot: "/tmp/repo", requestedBy: "agent" };
    const input = { action: "send" as const, agentId: "Developer", content: "Use the Scrum board first.", clientKey: "same-relay" };
    expect((await tool.execute(input, context)).ok).toBe(true);
    expect((await tool.execute(input, context)).ok).toBe(true);
    const reloaded = new TeamChatService(opened.db, sessions, profiles);
    const message = reloaded.history(owner, room.id)[0]!;
    expect(message.sender).toEqual({ kind: "chat", id: session.id, name: "Developer Chat", avatar: null, sourceSessionId: session.id });
    expect(message.content).toBe("Use the Scrum board first.");
    expect(reloaded.deliveries(owner, room.id)).toHaveLength(1);
    expect(reloaded.get(owner, room.id).projectPath).toBe("/tmp/repo");
    const agentSession = reloaded.deliveries(owner, room.id)[0]!.sessionId;
    expect(reloaded.sender(owner, agentSession, room.id)).toMatchObject({ kind: "agent", id: "Scrum" });
  });

  it("keeps the visible relay verbatim and labels the receiving model context", async () => {
    const dispatcher = vi.fn(async () => ({ content: "Reviewed." }));
    service.setDispatcher(dispatcher);
    const source = sessions.create({ userId: owner, name: "Long source chat title", projectPath: "/tmp/repo" });
    const tool = createTeamChatTool(service, sessions);
    const content = "Continue the unfinished review.\nKeep the existing worktree.";
    const result = await tool.execute({ action: "send", roomId: room.id, content, recipientIds: ["QA"], clientKey: "plain-relay" },
      { sessionId: source.id, userId: owner, projectRoot: "/tmp/repo", requestedBy: "agent" });
    expect(result.ok).toBe(true);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[0]?.status).toBe("completed"));
    expect(dispatcher).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ id: "QA" }),
      expect.stringContaining(JSON.stringify({ source: "chat", sessionId: source.id,
        messageId: service.history(owner, room.id)[0]!.id, request: content })),
      { runtimeMode: "supervised", allowedTools: null, consentSessionId: source.id });
    expect(service.history(owner, room.id)[0]).toMatchObject({ content, kind: "relay",
      sender: { kind: "chat", name: "Long source chat title", sourceSessionId: source.id } });
  });

  it("requires chat approval before delegation and retains the tool scope", async () => {
    profiles.savePersonaAgent(owner, { ...profile("Developer", "Scrum"), providerId: "jait", requiresApproval: false });
    const source = sessions.create({ userId: owner, name: "Supervised chat" });
    const tool = createTeamChatTool(service, sessions);
    const dispatch = vi.fn(async () => ({ content: "Reviewed" }));
    service.setDispatcher(dispatch);
    post("Build", "owner-full-access", ["Developer"]);
    const fullAccess = service.deliveries(owner, room.id)[0]!;
    const context = { sessionId: source.id, userId: owner, actionId: "source-action", projectRoot: "/tmp/repo", requestedBy: "agent",
      runtimeMode: "supervised", handoffToolScope: ["file.read", "team.chat"] };
    const input = { action: "send" as const, roomId: room.id, content: "Review the changes", kind: "question" as const,
      recipientIds: ["Developer"] };
    expect(profiles.getById(fullAccess.sessionId)).not.toHaveProperty("runtimeMode");
    expect((await tool.execute({ ...input, targetSessionId: fullAccess.sessionId }, context)).ok).toBe(false);
    expect(service.deliveries(owner, room.id)).toHaveLength(1);
    expect(dispatch).toHaveBeenCalledTimes(1);
    expect((await tool.execute(input, { ...context, threadLaunchApproved: true })).ok).toBe(true);
    const scoped = service.deliveries(owner, room.id)[1]!;
    await vi.waitFor(() => expect(profiles.handoffAuthority(owner, scoped.sessionId)).toEqual({
      runtimeMode: "full-access", allowedTools: ["file.read", "team.chat"], consentSessionId: source.id,
    }));
    expect(profiles.getById(scoped.sessionId)).not.toHaveProperty("runtimeMode");
    expect(service.history(owner, room.id).find(message => message.id === scoped.messageId)).not.toHaveProperty("handoffAuthority");
  });

  it("returns an attributed reply to the inviting chat from the existing work thread", async () => {
    const source = sessions.create({ userId: owner, name: "Project chat" });
    const tool = createTeamChatTool(service, sessions);
    const completion = vi.fn();
    service.onDeliveryCompletion = completion;
    const question = "What remains?";
    const dispatch = vi.fn(async (_delivery: unknown, _agent: unknown, prompt: string) => ({
      content: prompt.includes(question) ? "Only the review remains." : "Build complete.",
    }));
    service.setDispatcher(dispatch);
    post("Build", "build", ["Developer"]);
    const work = service.deliveries(owner, room.id)[0]!;
    const input = {
      action: "send" as const, roomId: room.id, content: question, kind: "question" as const,
      recipientIds: ["Developer"], targetSessionId: work.sessionId, clientKey: "invite", replyInSourceChat: true,
    };
    const context = { sessionId: source.id, userId: owner, requestedBy: "agent", projectRoot: "/tmp/repo", runtimeMode: "full-access" as const };
    expect((await tool.execute(input, context)).ok).toBe(true);
    expect((await tool.execute(input, context)).ok).toBe(true);
    await vi.waitFor(() => expect(completion).toHaveBeenCalledWith(expect.objectContaining({
      threadId: work.sessionId,
      invitedReply: expect.objectContaining({ sessionId: source.id, content: "Only the review remains." }),
    })));
    expect(dispatch).toHaveBeenCalledTimes(2);
    expect(service.deliveries(owner, room.id).map(delivery => delivery.sessionId)).toEqual([work.sessionId, work.sessionId]);
    const stored = opened.db.select().from(messages).where(eq(messages.sessionId, source.id)).all();
    expect(stored).toHaveLength(1);
    expect(stored[0]).toMatchObject({ role: "assistant", content: "Only the review remains." });
    expect(JSON.parse(stored[0]!.persona!)).toMatchObject({ id: "Developer", avatar: "Nova", sourceThreadId: work.sessionId });
  });

  it("runs independent threads for the same agent without duplicate execution", async () => {
    let finish!: () => void;
    const wait = new Promise<void>(resolve => { finish = resolve; });
    const dispatcher = vi.fn(async () => { await wait; return { content: "Implemented and ready for review." }; });
    service.setDispatcher(dispatcher);
    post("Ticket one", "one", ["Developer"]);
    post("Ticket two", "two", ["Developer"]);
    expect(dispatcher).toHaveBeenCalledTimes(2);
    const deliveries = service.deliveries(owner, room.id);
    expect(new Set(deliveries.map(delivery => delivery.sessionId)).size).toBe(2);
    for (const delivery of deliveries) expect(service.workForSession(owner, delivery.sessionId)).toMatchObject({ roomId: room.id, agentId: "Developer" });
    finish();
    await vi.waitFor(() => expect(service.deliveries(owner, room.id).every(delivery => delivery.status === "completed")).toBe(true));
    expect(service.history(owner, room.id).filter(message => message.kind === "result")).toHaveLength(2);
  });

  it("targets existing work without impersonating another agent or crossing rooms", () => {
    const original = post("Build", "build", ["Developer"]);
    const work = service.deliveries(owner, room.id)[0]!;
    service.post(owner, room.id, { content: "Change the acceptance criteria.", sender: sender("Developer"), recipientIds: ["Developer"], clientKey: "steer", targetSessionId: work.sessionId, parentMessageId: original.id });
    expect(service.deliveries(owner, room.id)[1]!.sessionId).toBe(work.sessionId);
    expect(() => service.post(owner, room.id, { content: "Wrong owner", sender: human, recipientIds: ["QA"], clientKey: "invalid-steer", targetSessionId: work.sessionId })).toThrow("Target");
    const privateChat = sessions.create({ userId: "other" });
    expect(() => service.sender(owner, privateChat.id, room.id)).toThrow("Source chat");
  });

  it("requires independent verification for the current goal and evidence for all criteria", () => {
    const lead = sender("Scrum");
    service.setGoal(owner, room.id, "Ship notifications", ["Tests pass", "QA approves"], lead);
    expect(() => service.completeGoal(owner, room.id, ["Tests pass"], lead)).toThrow("every");
    expect(() => service.completeGoal(owner, room.id, ["Test report", "QA report"], lead)).toThrow("independent");
    service.post(owner, room.id, { content: "Verified the test run. Acceptance review is still open.", clientKey: "verify-tests", sender: sender("QA"), kind: "verification", recipientIds: [] });
    service.updateMilestone(owner, room.id, { criterion: 0, status: "met", evidence: ["test log"] }, lead);
    expect(() => service.completeGoal(owner, room.id, ["test log", "QA report"], lead)).toThrow("QA approves");
    expect(service.get(owner, room.id).goal?.status).toBe("active");
    service.post(owner, room.id, { content: "QA approves the final artifact.", clientKey: "verify-acceptance", sender: sender("QA"), kind: "verification", recipientIds: [] });
    service.updateMilestone(owner, room.id, { criterion: 1, status: "met", evidence: ["QA report"] }, lead);
    expect(service.completeGoal(owner, room.id, ["test log", "QA report"], lead).goal?.status).toBe("completed");
    service.setGoal(owner, room.id, "Next ticket", ["Acceptance"], lead);
    expect(() => service.completeGoal(owner, room.id, ["Old QA report"], lead)).toThrow("independent");
    expect(() => service.setGoal(owner, room.id, "Take over", ["Test"], sender("Developer"))).toThrow("coordinator");
  });

  it("resumes the coordinator once when they finish a turn with an unstaffed review", async () => {
    service.setGoal(owner, room.id, "Ship approval prompts", ["Implementation is on main", "QA reviews final commit"], human);
    service.updateMilestone(owner, room.id, { criterion: 0, status: "met", evidence: ["Commit on main"] }, sender("Scrum"));
    service.updateMilestone(owner, room.id, { criterion: 1, status: "active", ownerId: "QA" }, sender("Scrum"));
    const dispatcher = vi.fn<Parameters<TeamChatService["setDispatcher"]>[0]>(async () => ({ content: "The implementation is on main." }));
    service.setDispatcher(dispatcher);
    post("Finish the approval prompts milestone", "finish-approvals", ["Scrum"]);

    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(2));
    expect(dispatcher.mock.calls[1]?.[0].sessionId).toBe(dispatcher.mock.calls[0]?.[0].sessionId);
    expect(dispatcher.mock.calls[1]?.[2]).toContain("QA reviews final commit");
    expect(service.get(owner, room.id).goal?.status).toBe("active");
    await vi.waitFor(() => expect(service.history(owner, room.id).filter(message => message.kind === "blocked")).toHaveLength(1));
    await service.recover();
    expect(dispatcher).toHaveBeenCalledTimes(2);
    expect(service.history(owner, room.id).filter(message => message.kind === "blocked")).toHaveLength(1);
  });

  it("follows up once after a completed coordinator review reports a blocker", async () => {
    service.setGoal(owner, room.id, "Ship approval prompts", ["Implementation", "Independent review"], human);
    service.updateMilestone(owner, room.id, { criterion: 0, status: "blocked", ownerId: "Developer", blockedReason: "Provider rate limit" }, sender("Scrum"));
    service.updateMilestone(owner, room.id, { criterion: 1, status: "active", ownerId: "QA" }, sender("Scrum"));
    const dispatcher = vi.fn<Parameters<TeamChatService["setDispatcher"]>[0]>(async delivery => {
      opened.sqlite.prepare("UPDATE agent_threads SET status = 'completed' WHERE id = ?").run(delivery.sessionId);
      service.post(owner, room.id, {
        content: "Implementation is still blocked by the provider rate limit.", clientKey: `review-blocked:${delivery.id}`,
        sender: { ...sender("Scrum"), sourceSessionId: delivery.sessionId }, kind: "blocked", recipientIds: [],
      });
      return { content: "Reported the blocker." };
    });
    service.setDispatcher(dispatcher);
    service.post(owner, room.id, { content: "Review the failure", clientKey: "review-failure", sender: human, kind: "review", recipientIds: ["Scrum"] });

    await vi.waitFor(() => expect(service.deliveries(owner, room.id).map(delivery => delivery.status)).toEqual(["failed", "failed"]));
    expect(dispatcher.mock.calls[1]?.[0].sessionId).toBe(dispatcher.mock.calls[0]?.[0].sessionId);
    expect(dispatcher.mock.calls[1]?.[2]).toContain("Independent review");
    await service.recover();
    expect(dispatcher).toHaveBeenCalledTimes(2);
    expect(service.get(owner, room.id).goal?.status).toBe("active");
  });

  it("does not wake the coordinator while a reviewer is already running", async () => {
    service.setGoal(owner, room.id, "Ship approval prompts", ["Independent review"], human);
    service.updateMilestone(owner, room.id, { criterion: 0, status: "active", ownerId: "QA" }, sender("Scrum"));
    let releaseReviewer: () => void = () => {};
    const reviewFinished = new Promise<void>(resolve => { releaseReviewer = resolve; });
    const dispatcher = vi.fn<Parameters<TeamChatService["setDispatcher"]>[0]>(async (_delivery, agent) => {
      if (agent.id === "QA") await reviewFinished;
      return { content: "Work update." };
    });
    service.setDispatcher(dispatcher);
    post("Review the final commit", "already-reviewing", ["QA"]);
    post("Coordinate delivery", "review-coordinator", ["Scrum"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id).map(delivery => delivery.status)).toEqual(["running", "completed"]));
    expect(dispatcher).toHaveBeenCalledTimes(2);
    const coordinator = service.deliveries(owner, room.id)[1]!;
    service.threadTurnSettled(coordinator.sessionId);
    expect(dispatcher).toHaveBeenCalledTimes(2);
    service.updateMilestone(owner, room.id, { criterion: 0, status: "met", evidence: ["QA report"] }, sender("Scrum"));
    releaseReviewer();
    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(3));
    await vi.waitFor(() => expect(service.deliveries(owner, room.id).every(delivery => delivery.status === "completed")).toBe(true));
    expect(service.history(owner, room.id).some(message => message.coordinationEvent?.kind === "goal-follow-up")).toBe(false);
  });

  it("recovers queued work and surfaces interrupted work without replaying it", async () => {
    post("Before restart", "restart", ["Developer"]);
    const delivery = service.deliveries(owner, room.id)[0]!;
    opened.sqlite.prepare("UPDATE team_room_deliveries SET status = 'running' WHERE id = ?").run(delivery.id);
    const dispatcher = vi.fn(async () => ({ content: "should not run" }));
    const restored = new TeamChatService(opened.db, sessions, profiles);
    restored.setDispatcher(dispatcher); await restored.recover();
    expect(dispatcher).not.toHaveBeenCalled();
    expect(restored.deliveries(owner, room.id)[0]!.status).toBe("interrupted");
    restored.close();
  });

  it("treats explicit blockers as failed and asks the manager to recover once", async () => {
    const dispatcher = vi.fn(async (delivery, agent) => {
      if (agent.id === "Developer") {
        service.post(owner, room.id, { sender: { ...sender(agent.id), sourceSessionId: delivery.sessionId },
          content: "Bun is unavailable; prepare the test runtime.", kind: "blocked", recipientIds: [],
          clientKey: "explicit-block", parentMessageId: delivery.messageId });
        return { content: "I could not run tests." };
      }
      return { content: "Escalated the environment blocker." };
    });
    service.setDispatcher(dispatcher);
    post("Verify the change", "blocked-work", ["Developer"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[0]?.status).toBe("failed"));
    await vi.waitFor(() => expect(dispatcher).toHaveBeenCalledTimes(2));
    expect(service.deliveries(owner, room.id)[0]?.error).toContain("Bun is unavailable");
    expect(service.history(owner, room.id).filter(message => message.kind === "review")).toHaveLength(1);
    expect(service.history(owner, room.id).find(message => message.kind === "review")).toMatchObject({ recipientIds: ["Scrum"] });
    expect(service.history(owner, room.id).filter(message => message.kind === "blocked")).toHaveLength(1);
  });

  it("escalates provider failures once and stops when the coordinator also fails", async () => {
    const dispatcher = vi.fn(async () => { throw new Error("Provider request failed"); });
    service.setDispatcher(dispatcher);
    post("Implement", "provider-failure", ["Developer"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)).toHaveLength(2));
    await vi.waitFor(() => expect(service.deliveries(owner, room.id).every(item => item.status === "failed")).toBe(true));
    expect(dispatcher).toHaveBeenCalledTimes(2);
    expect(service.history(owner, room.id).filter(message => message.kind === "blocked")).toHaveLength(2);
    expect(service.history(owner, room.id).filter(message => message.kind === "review")).toHaveLength(1);
  });

  it("does not wake paused managers or recover a closed goal", async () => {
    profiles.savePersonaAgent(owner, { ...profile("Scrum"), paused: true });
    const dispatcher = vi.fn(async () => { throw new Error("Tool consent timed out"); });
    service.setDispatcher(dispatcher);
    post("Implement", "paused-manager", ["Developer"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[0]?.status).toBe("failed"));
    expect(dispatcher).toHaveBeenCalledTimes(1);
    profiles.savePersonaAgent(owner, profile("Scrum"));
    service.setGoal(owner, room.id, "Done", ["verified"], human);
    service.completeGoal(owner, room.id, ["test evidence"], human);
    post("Implement", "closed-goal", ["Developer"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[1]?.status).toBe("failed"));
    expect(service.deliveries(owner, room.id)).toHaveLength(2);
  });

  it.each([
    { kinds: ["blocked", "verification"] as const, status: "completed" },
    { kinds: ["verification", "blocked"] as const, status: "failed" },
  ])("uses persisted order for same-millisecond outcomes: $status", async ({ kinds, status }) => {
    // Force valid IDs in descending lexical order within one millisecond.
    // This also checks assignment/outcome association and restart history.
    let suffix = 0xffffffffffff;
    vi.spyOn(uuidIds, "uuidv7").mockImplementation(() =>
      "019fe795-0000-7000-8000-" + (suffix--).toString(16).padStart(12, "0"));
    service.setDispatcher(async (delivery, agent) => {
      for (const kind of kinds) service.post(owner, room.id, {
        sender: { ...sender(agent.id), sourceSessionId: delivery.sessionId }, content: kind,
        kind, recipientIds: [], clientKey: delivery.id + ":" + kind, parentMessageId: delivery.messageId,
      });
      return { content: "Verified." };
    });
    post("Verify", "resolved-blocker", ["QA"]);
    await vi.waitFor(() => expect(service.deliveries(owner, room.id)[0]?.status).toBe(status));
    const outcomes = service.history(owner, room.id).filter(message => kinds.includes(message.kind as typeof kinds[number]) && message.sender.id === "QA");
    expect(outcomes.map(message => message.kind)).toEqual([...kinds]);
    if (status === "completed") expect(service.deliveries(owner, room.id)).toHaveLength(1);
  });

  // Room history, delivery settlement and goal verification all order messages by id, so a
  // burst of messages created inside one millisecond must still be read back in post order.
  it("reads back room history in post order for messages created in the same millisecond", () => {
    vi.spyOn(Date, "now").mockReturnValue(new Date("2024-06-15T12:34:56.789Z").getTime());
    const posted = Array.from({ length: 40 }, (_, index) => post("Burst " + index, "burst-" + index));
    const history = service.history(owner, room.id).filter(item => item.content.startsWith("Burst "));
    expect(history.map(item => item.id)).toEqual(posted.map(item => item.id));
  });

  // Same-turn blocker + verification is the delivery-status contract: settlement must follow
  // creation order, not the random tail of the ids, however often the turn is repeated.
  it("settles a same-turn blocker resolved by verification as completed on repeated turns", async () => {
    vi.spyOn(Date, "now").mockReturnValue(new Date("2024-06-15T12:34:56.789Z").getTime());
    service.setDispatcher(async (delivery, agent) => {
      for (const kind of ["blocked", "verification"] as const) service.post(owner, room.id, {
        sender: { ...sender(agent.id), sourceSessionId: delivery.sessionId }, content: kind,
        kind, recipientIds: [], clientKey: delivery.id + ":" + kind, parentMessageId: delivery.messageId,
      });
      return { content: "Verified." };
    });
    for (let round = 0; round < 25; round += 1) {
      const message = post("Verify " + round, "resolved-blocker-" + round, ["QA"]);
      await vi.waitFor(() => {
        const delivery = service.deliveries(owner, room.id).find(item => item.messageId === message.id);
        expect({ round, status: delivery?.status, error: delivery?.error }).toEqual({ round, status: "completed", error: null });
      }, { timeout: 2_000, interval: 10 });
    }
  });

  it("bounds handoff loops and makes paused-recipient failures visible", () => {
    let parent = post("Start", "start", []);
    for (let depth = 1; depth <= 33; depth++) parent = service.post(owner, room.id, { content: "Round " + depth, clientKey: String(depth), sender: sender("Developer"), recipientIds: [], parentMessageId: parent.id });
    expect(() => service.post(owner, room.id, { content: "Loop", clientKey: "loop", sender: sender("Developer"), kind: "assignment", recipientIds: ["QA"], parentMessageId: parent.id })).toThrow("Handoff limit");
    profiles.savePersonaAgent(owner, { ...profile("QA", "Scrum"), paused: true });
    post("Review", "paused", ["QA"]);
    expect(service.deliveries(owner, room.id).at(-1)).toMatchObject({ status: "failed", error: "Agent is paused." });
  });
  it("#271 postNoRouting creates a passive question message with no deliveries", () => {
    const message = service.postNoRouting(owner, room.id, {
      content: "Ship now?", sender: sender("Developer"), kind: "question", clientKey: "question:q-1",
    });
    expect(message.kind).toBe("question");
    expect(service.history(owner, room.id).map(found => found.id)).toContain(message.id);
    expect(service.deliveries(owner, room.id).filter(delivery => delivery.messageId === message.id)).toEqual([]);
    // Same clientKey dedupes instead of posting a second passive copy.
    const again = service.postNoRouting(owner, room.id, {
      content: "Ship now?", sender: sender("Developer"), kind: "question", clientKey: "question:q-1",
    });
    expect(again.id).toBe(message.id);
  });

  it("blocks self-assignment without targetSessionId to prevent duplicate self-cloning", () => {
    expect(() => service.post(owner, room.id, {
      sender: sender("Developer"),
      kind: "assignment",
      recipientIds: ["Developer"],
      clientKey: "self-clone",
      content: "Implement slice 2 myself",
    })).toThrow(/cannot assign a new work thread to yourself/i);
  });

  it("reuses the manager's active running thread for recovery escalations and milestone wakeups", async () => {
    service.setGoal(owner, room.id, "Ship feature", ["Implement core"], human);
    // Start a running thread for Scrum and a completed older thread for Scrum.
    post("Kickoff 1", "scrum-1", ["Scrum"]);
    post("Kickoff 2", "scrum-2", ["Scrum"]);
    const scrumDeliveries = service.deliveries(owner, room.id).filter(d => d.agentId === "Scrum");
    const runningScrumThread = scrumDeliveries[0]!.sessionId;
    const olderScrumThread = scrumDeliveries[1]!.sessionId;
    profiles.update(runningScrumThread, { status: "running" });
    profiles.update(olderScrumThread, { status: "completed" });

    // Developer gets assigned, then fails -> recovery should target the running Scrum thread.
    post("Build core", "dev-1", ["Developer"]);
    const devDelivery = service.deliveries(owner, room.id).find(d => d.agentId === "Developer")!;
    service.setDispatcher(async (delivery, agent) => {
      if (agent.id === "Developer") throw new Error("Build failed");
      return { content: "Acknowledged" };
    });
    // Trigger recovery by posting milestone active from Developer -> should prefer runningScrumThread.
    service.updateMilestone(owner, room.id, { criterion: 0, status: "active", ownerId: "Developer", evidence: ["Started"] }, sender("Scrum"));
    service.updateMilestone(owner, room.id, { criterion: 0, status: "blocked", blockedReason: "Need decision" }, { ...sender("Developer"), sourceSessionId: devDelivery.sessionId });
    const wakeupDelivery = service.deliveries(owner, room.id).filter(d => d.agentId === "Scrum").at(-1)!;
    expect(wakeupDelivery.sessionId).toBe(runningScrumThread);
  });

  it("hands running deliveries with pending restart recovery over instead of interrupting them", async () => {
    post("Long task before restart", "auto-recover", ["Developer"]);
    const delivery = service.deliveries(owner, room.id)[0]!;
    profiles.markRunning(delivery.sessionId, "live-session");
    opened.sqlite.prepare("UPDATE team_room_deliveries SET status = 'running' WHERE id = ?").run(delivery.id);
    // Simulate startup restart recovery having queued the running thread.
    profiles.queueRestartRecovery();
    const dispatcher = vi.fn(async () => ({ content: "should not replay" }));
    const restored = new TeamChatService(opened.db, sessions, profiles);
    restored.setDispatcher(dispatcher);
    await restored.recover();
    expect(dispatcher).not.toHaveBeenCalled();
    expect(restored.deliveries(owner, room.id)[0]!.status).toBe("delivered");
    expect(restored.history(owner, room.id).filter(m => m.kind === "blocked")).toHaveLength(0);
    restored.close();
  });
});

it("rejects malformed work metadata and cyclic reporting chains", () => {
  const teamWork = { roomId: "r", agentId: "a", deliveryId: "d", messageId: "m" };
  expect(readTeamWork(JSON.stringify({ teamWork }))).toEqual(teamWork);
  expect(readTeamWork(JSON.stringify({ teamWork: { roomId: "r" } }))).toBeNull();
  expect(readTeamWork("{bad")).toBeNull();
  expect(() => teamRoot("missing", [])).toThrow("Agent not found");
  expect(() => teamRoot("a", [profile("a", "b"), profile("b", "a")])).toThrow("cycle");
});
