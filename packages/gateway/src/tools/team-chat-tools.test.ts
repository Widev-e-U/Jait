import { describe, expect, it, vi } from "vitest";
import type { TeamChatService } from "../services/team-chat.js";
import type { SessionService } from "../services/sessions.js";
import { createTeamChatTool } from "./team-chat-tools.js";
const context = { sessionId: "team-tests", actionId: "team-action", projectRoot: "/project", requestedBy: "test", userId: "owner-1" };
function fixture() {
  const room = { id: "room-1", rootAgentId: "manager-1", name: "Developer team" };
  const sender = { kind: "chat", sourceSessionId: context.sessionId };
  const service = {
    list: vi.fn().mockReturnValue([room]), workForSession: vi.fn().mockReturnValue(null),
    ensureRoom: vi.fn().mockReturnValue(room), get: vi.fn().mockReturnValue(room),
    roomMembers: vi.fn().mockReturnValue([{ id: "reviewer-1" }]), history: vi.fn().mockReturnValue([]),
    deliveries: vi.fn().mockReturnValue([{ messageId: "message-1", recipientId: "reviewer-1" }]),
    sender: vi.fn().mockReturnValue(sender), setGoal: vi.fn().mockReturnValue(room),
    updateMilestone: vi.fn().mockReturnValue(room), completeGoal: vi.fn().mockReturnValue(room),
    postRouted: vi.fn().mockResolvedValue({ id: "message-1" }), threadById: vi.fn().mockReturnValue(null),
  };
  const tool = createTeamChatTool(service as unknown as TeamChatService, {} as SessionService);
  return { service, tool, room, sender };
}
describe("team.chat", () => {
  it("requires authentication before accessing a room", async () => {
    const f = fixture();
    expect((await f.tool.execute({ action: "list" }, { ...context, userId: undefined })).ok).toBe(false);
    expect(f.service.list).not.toHaveBeenCalled();
  });
  it("lists rooms belonging to the caller", async () => {
    const f = fixture();
    expect(await f.tool.execute({ action: "list" }, context)).toMatchObject({ ok: true, data: { rooms: [f.room] } });
    expect(f.service.list).toHaveBeenCalledWith("owner-1");
  });
  it("gets members, messages and deliveries from the selected room", async () => {
    const f = fixture();
    expect(await f.tool.execute({ action: "get", roomId: "room-1" }, context)).toMatchObject({ ok: true, data: { room: f.room, members: [{ id: "reviewer-1" }], messages: [] } });
    expect(f.service.get).toHaveBeenCalledWith("owner-1", "room-1");
    expect(f.service.history).toHaveBeenCalledWith("owner-1", "room-1");
  });
  it("paginates room history and scoped deliveries when historyPage is available", async () => {
    const f = fixture();
    const historyPage = vi.fn().mockReturnValue({
      messages: [{ id: "m-2", content: "Second" }, { id: "m-3", content: "Third" }],
      hasMore: true,
    });
    const deliveriesFor = vi.fn().mockReturnValue([{ messageId: "m-3", status: "running" }]);
    Object.assign(f.service, { historyPage, deliveriesFor });
    const result = await f.tool.execute({ action: "get", roomId: "room-1", limit: 200, beforeId: "m-4" }, context);
    expect(result).toMatchObject({
      ok: true,
      data: {
        room: f.room,
        messages: [{ id: "m-2" }, { id: "m-3" }],
        hasMore: true,
        nextBeforeId: "m-2",
        deliveries: [{ messageId: "m-3", status: "running" }],
      },
    });
    expect(historyPage).toHaveBeenCalledWith("owner-1", "room-1", 100, "m-4");
    expect(deliveriesFor).toHaveBeenCalledWith("owner-1", "room-1", new Set(["m-2", "m-3"]));
    expect(f.service.history).not.toHaveBeenCalled();

    // Defaults to 50 recent messages when limit is omitted.
    await f.tool.execute({ action: "get", roomId: "room-1" }, context);
    expect(historyPage).toHaveBeenLastCalledWith("owner-1", "room-1", 50, undefined);
  });
  it("guides callers to action=get when they guess an invalid read action", async () => {
    const f = fixture();
    const result = await f.tool.execute({ action: "read", roomId: "room-1" } as never, context);
    expect(result.ok).toBe(false);
    expect(result.message).toContain('action="get"');
  });
  it("relays from a normal chat with attribution, addressed recipients and a stable retry key", async () => {
    const f = fixture();
    expect((await f.tool.execute({ action: "send", roomId: "room-1", content: "Review the test results", recipientIds: ["reviewer-1"], kind: "assignment" }, context)).ok).toBe(true);
    expect(f.service.postRouted).toHaveBeenCalledWith("owner-1", "room-1", expect.objectContaining({
      content: "Review the test results", sender: f.sender, kind: "relay",
      recipientIds: ["reviewer-1"], clientKey: "team-action",
    }));
  });
  it("rejects an empty message without creating a delivery", async () => {
    const f = fixture();
    expect((await f.tool.execute({ action: "send", roomId: "room-1", content: " " }, context)).ok).toBe(false);
    expect(f.service.postRouted).not.toHaveBeenCalled();
  });
  it("records goal criteria through the service", async () => {
    const f = fixture();
    expect((await f.tool.execute({ action: "goal", roomId: "room-1", content: "Verify tools", criteria: ["Browser passes"] }, context)).ok).toBe(true);
    expect(f.service.setGoal).toHaveBeenCalledWith("owner-1", "room-1", "Verify tools", ["Browser passes"], f.sender);
  });
  it("updates one milestone with its owner, evidence and revision", async () => {
    const f = fixture();
    const result = await f.tool.execute({ action: "milestone", roomId: "room-1", criterionIndex: 1,
      status: "active", ownerId: "reviewer-1", evidence: ["Started"], revision: 3 }, context);
    expect(result.ok).toBe(true);
    expect(f.service.updateMilestone).toHaveBeenCalledWith("owner-1", "room-1", {
      criterion: 1, status: "active", evidence: ["Started"], ownerId: "reviewer-1",
      blockedReason: undefined, expectedRevision: 3,
    }, f.sender);
  });
  it("rejects a milestone update without a criterion and status", async () => {
    const f = fixture();
    const result = await f.tool.execute({ action: "milestone", roomId: "room-1", evidence: ["Started"] } as never, context);
    expect(result.ok).toBe(false);
    expect(result.message).toContain("criterionIndex");
    expect(f.service.updateMilestone).not.toHaveBeenCalled();
  });
  it("requires service verification before reporting a goal complete", async () => {
    const f = fixture();
    f.service.completeGoal.mockImplementation(() => { throw new Error("Independent verification required"); });
    expect(await f.tool.execute({ action: "complete", roomId: "room-1", evidence: ["Browser checks passed"] }, context)).toEqual({ ok: false, message: "Independent verification required" });
  });
  it("returns verified completion with its evidence", async () => {
    const f = fixture();
    expect((await f.tool.execute({ action: "complete", roomId: "room-1", evidence: ["Browser checks passed"] }, context)).ok).toBe(true);
    expect(f.service.completeGoal).toHaveBeenCalledWith("owner-1", "room-1", ["Browser checks passed"], f.sender);
  });
  it.each([1, 3])("keeps agent-only messages private with a hierarchy of %i", async (size) => {
    const f = fixture();
    const deliverDirectChat = vi.fn().mockResolvedValue({ sessionId: "chat-1", agent: { id: "solo-1", name: "James" } });
    Object.assign(f.service, {
      hierarchyMemberCount: vi.fn().mockReturnValue(size),
      profileById: vi.fn().mockReturnValue({ id: "solo-1", name: "James" }),
      profileForSession: vi.fn().mockReturnValue(undefined),
      isDirectProfileChat: vi.fn().mockReturnValue(false),
      deliverDirectChat,
    });
    const result = await f.tool.execute({ action: "send", agentId: "solo-1", content: "Check the notes" }, context);
    expect(result).toMatchObject({ ok: true, data: { sessionId: "chat-1", destinationLinks: [{ href: "/chat?sessionId=chat-1" }] } });
    expect(result.message).toContain("no team chat was created");
    expect(f.service.ensureRoom).not.toHaveBeenCalled();
    expect(f.service.postRouted).not.toHaveBeenCalled();
    expect(deliverDirectChat).toHaveBeenCalledWith("owner-1", "solo-1", "Check the notes", expect.objectContaining({ consentSessionId: "team-tests" }));
  });
  it("never falls back to the team when private delivery fails", async () => {
    const f = fixture();
    Object.assign(f.service, {
      hierarchyMemberCount: vi.fn().mockReturnValue(3),
      deliverDirectChat: vi.fn().mockResolvedValue(undefined),
    });
    const result = await f.tool.execute({ action: "send", agentId: "manager-1", content: "Private" }, context);
    expect(result.ok).toBe(false);
    expect(f.service.ensureRoom).not.toHaveBeenCalled();
    expect(f.service.postRouted).not.toHaveBeenCalled();
  });
  it("never creates a team room from a direct agent chat", async () => {
    const f = fixture();
    Object.assign(f.service, {
      hierarchyMemberCount: vi.fn().mockReturnValue(3),
      findRoom: vi.fn().mockReturnValue(undefined),
      isDirectProfileChat: vi.fn().mockReturnValue(true),
    });
    const result = await f.tool.execute({ action: "send", agentId: "manager-1", content: "Status?" }, context);
    expect(result).toMatchObject({ ok: false });
    expect(result.message).toContain("never create team chats");
    expect(f.service.ensureRoom).not.toHaveBeenCalled();
    expect(f.service.postRouted).not.toHaveBeenCalled();
  });
  it("still creates the hierarchy room for multi-agent team work outside direct chats", async () => {
    const f = fixture();
    Object.assign(f.service, {
      hierarchyMemberCount: vi.fn().mockReturnValue(3),
      findRoom: vi.fn().mockReturnValue(undefined),
      isDirectProfileChat: vi.fn().mockReturnValue(false),
    });
    const result = await f.tool.execute({ action: "send", agentId: "manager-1", recipientIds: ["reviewer-1"], content: "Coordinate the release" }, context);
    expect(result.ok).toBe(true);
    expect(f.service.ensureRoom).toHaveBeenCalledWith("owner-1", "manager-1", "team-tests");
    expect(f.service.postRouted).toHaveBeenCalled();
  });
  it("reports inaccessible rooms without sending a message", async () => {
    const f = fixture();
    f.service.get.mockImplementation(() => { throw new Error("Room not found"); });
    expect(await f.tool.execute({ action: "get", roomId: "foreign-room" }, context)).toEqual({ ok: false, message: "Room not found" });
    expect(f.service.postRouted).not.toHaveBeenCalled();
  });
});

it("keeps running deliveries across history pages without exposing unrelated completed deliveries", async () => {
  const { service, tool } = fixture();
  Object.assign(service, { historyPage: () => ({ messages: [{ id: "m" }], hasMore: false }) });
  const visible = [{ messageId: "m", status: "done" }, { messageId: "older", status: "running" }];
  service.deliveries.mockReturnValue([...visible, { messageId: "other", status: "done" }]);
  const result = await tool.execute({ action: "get", roomId: "room-1" }, context);
  expect(result).toMatchObject({ ok: true, data: { deliveries: visible } });
});
