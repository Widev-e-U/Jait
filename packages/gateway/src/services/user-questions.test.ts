import { afterEach, describe, expect, it, vi } from "vitest";
import { UserQuestionService } from "./user-questions.js";

afterEach(() => {
  vi.useRealTimers();
});

describe("UserQuestionService", () => {
  it("lists pending requests and resolves submitted answers", async () => {
    const service = new UserQuestionService();
    const resolvedStatuses: string[] = [];
    const observedRequests: string[] = [];
    const trackedService = new UserQuestionService({
      onRequest: (request) => observedRequests.push(request.title),
      onResolved: (request) => resolvedStatuses.push(request.status),
    });

    const resultPromise = trackedService.ask({
      sessionId: "session-1",
      userId: "user-1",
      requestedBy: "user.ask",
      title: "Deployment target",
      questions: [{
        id: "target",
        header: "Target",
        question: "Where should this deploy?",
        options: [{ label: "staging" }, { label: "production" }],
      }],
    });

    const [request] = trackedService.listPending("session-1", "user-1");
    expect(request).toMatchObject({
      sessionId: "session-1",
      userId: "user-1",
      title: "Deployment target",
      status: "pending",
    });
    expect(observedRequests).toEqual(["Deployment target"]);

    expect(trackedService.submit(request!.id, {
      answers: {
        target: { selected: ["staging"], freeText: null, skipped: false },
      },
    }, "user-1")).toBe("submitted");

    await expect(resultPromise).resolves.toEqual({
      answers: {
        target: { selected: ["staging"], freeText: null, skipped: false },
      },
    });
    expect(trackedService.listPending("session-1", "user-1")).toHaveLength(0);
    expect(resolvedStatuses).toEqual(["submitted"]);
    expect(service.listPending()).toHaveLength(0);
  });

  it("rejects resolution by the wrong user and keeps unanswered requests pending", async () => {
    vi.useFakeTimers();
    const service = new UserQuestionService();

    const resultPromise = service.ask({
      sessionId: "session-1",
      userId: "user-1",
      title: "Runtime choice",
      questions: [{ id: "runtime", header: "Runtime", question: "Which runtime?" }],
    });
    const [request] = service.listPending("session-1", "user-1");

    expect(service.cancel(request!.id, "user-2")).toBe("forbidden");
    // Internal callers without a user id still resolve non-room requests.
    expect(service.submit(request!.id, { answers: {} })).toBe("submitted");
    expect(service.listPending("session-1", "user-1")).toHaveLength(0);
    await expect(resultPromise).resolves.toEqual({ answers: {} });

    const second = service.ask({
      sessionId: "session-1",
      userId: "user-1",
      title: "Second choice",
      questions: [{ id: "runtime", header: "Runtime", question: "Which runtime?" }],
    });
    const [fresh] = service.listPending("session-1", "user-1");
    vi.advanceTimersByTime(24 * 60 * 60 * 1000);
    expect(vi.getTimerCount()).toBe(0);
    expect(service.listPending("session-1", "user-1")).toHaveLength(1);
    expect(fresh!.expiresAt).toBeNull();
    expect(service.cancel(fresh!.id, "user-1")).toBe("submitted");
    await expect(second).resolves.toBeNull();
    expect(service.listPending("session-1", "user-1")).toHaveLength(0);
  });
  it("accepts an answer after the former five-minute deadline", async () => {
    vi.useFakeTimers();
    const service = new UserQuestionService();
    const promise = service.ask({ sessionId: "session-1", userId: "user-1",
      questions: [{ id: "choice", header: "Choice", question: "Which one?" }] });
    vi.advanceTimersByTime(24 * 60 * 60 * 1000);
    const [request] = service.listPending("session-1", "user-1");
    expect(request).toBeDefined();
    const answers = { choice: { selected: ["yes"], freeText: null, skipped: false } };
    expect(service.submit(request!.id, { answers }, "user-1")).toBe("submitted");
    await expect(promise).resolves.toEqual({ answers });
    expect(service.listPending()).toEqual([]);
  });

});


describe("detached question continuation", () => {
  it.each(["user.ask", "browser.handoff"])("wakes an idle %s once and retains its result", async (tool) => {
    vi.useFakeTimers();
    const service = new UserQuestionService();
    const wake = vi.fn();
    service.onDetachedResolved = wake;
    const id = service.startResumable({ sessionId: "chat", userId: "owner", requestedBy: tool,
      questions: [{ id: "browser", header: "Browser", question: "Finish in the browser" }] });
    const wait = service.waitForAnswer(id, "chat", "owner");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(await wait).toEqual({ status: "pending" });
    expect(wake).not.toHaveBeenCalled();
    expect(service.submit(id, { answers: {} }, "other")).toBe("forbidden");
    expect(wake).not.toHaveBeenCalled();
    const result = { answers: { browser: { selected: ["Done"], freeText: null, skipped: false } } };
    expect(service.submit(id, result, "owner")).toBe("submitted");
    expect(wake).toHaveBeenCalledTimes(1);
    expect(wake.mock.calls[0]![0]).toMatchObject({ id, sessionId: "chat", requestedBy: tool, status: "submitted" });
    expect(service.submit(id, result, "owner")).toBe("answered");
    expect(await service.waitForAnswer(id, "other-chat", "owner")).toEqual({ status: "missing" });
    expect(await service.waitForAnswer(id, "chat", "owner")).toEqual({ status: "answered", result });
    expect(wake).toHaveBeenCalledTimes(1);
  });

  it("resumes an attached wait directly without starting another turn", async () => {
    vi.useFakeTimers();
    const service = new UserQuestionService();
    const wake = vi.fn();
    service.onDetachedResolved = wake;
    const id = service.startResumable({ sessionId: "chat", questions: [] });
    const first = service.waitForAnswer(id, "chat");
    await vi.advanceTimersByTimeAsync(60_000);
    await first;
    const attached = service.waitForAnswer(id, "chat");
    service.cancel(id);
    expect(await attached).toEqual({ status: "answered", result: null });
    expect(wake).not.toHaveBeenCalled();
  });

  it("room-linked requests require the room owner and list per room", async () => {
    const service = new UserQuestionService({ roomOwner: (roomId) => roomId === "room-1" ? "owner-1" : null });
    // #271 core path: asker (member-1) != room owner (owner-1). The old
    // fixture used asker == owner, which hid the isForbidden ordering bug.
    const asked = service.ask({
      sessionId: "session-1", userId: "member-1", roomId: "room-1",
      title: "Room choice",
      questions: [{ id: "choice", header: "Choice", question: "Pick one?" }],
    });
    const [request] = service.listPendingForRoom("room-1");
    expect(request?.id).toBeDefined();
    expect(request?.roomId).toBe("room-1");
    expect(request?.userId).toBe("member-1");
    service.setRoomMessageId(request!.id, "msg-1");
    expect(service.listPendingForRoom("room-1")[0]!.roomMessageId).toBe("msg-1");
    expect(service.listPendingForRoom("room-other")).toEqual([]);
    // The asker is request.userId but NOT the room owner: forbidden.
    expect(service.submit(request!.id, { answers: {} }, "member-1")).toBe("forbidden");
    expect(service.cancel(request!.id, "member-1")).toBe("forbidden");
    expect(service.submit(request!.id, { answers: {} }, "someone-else")).toBe("forbidden");
    // No user id can never be verified as the room owner.
    expect(service.submit(request!.id, { answers: {} })).toBe("forbidden");
    expect(service.cancel(request!.id)).toBe("forbidden");
    // Only the room owner may answer, even though owner-1 != request.userId.
    expect(service.submit(request!.id, { answers: {} }, "owner-1")).toBe("submitted");
    expect(service.submit(request!.id, { answers: {} }, "owner-1")).toBe("answered");
    await expect(asked).resolves.toEqual({ answers: {} });

    // #271 regression: a team member asks (userId = asker), the room owner
    // answers. The room-owner rule alone decides — the generic userId check
    // must not lock the owner out (403), and the asker must not answer.
    const memberAsked = service.ask({
      sessionId: "session-2", userId: "member-1", roomId: "room-1",
      title: "Member choice",
      questions: [{ id: "choice", header: "Choice", question: "Pick one?" }],
    });
    const [memberRequest] = service.listPendingForRoom("room-1");
    expect(memberRequest?.userId).toBe("member-1");
    expect(service.submit(memberRequest!.id, { answers: {} }, "member-1")).toBe("forbidden");
    expect(service.cancel(memberRequest!.id, "member-1")).toBe("forbidden");
    expect(service.submit(memberRequest!.id, { answers: {} }, "someone-else")).toBe("forbidden");
    expect(service.submit(memberRequest!.id, { answers: {} }, "owner-1")).toBe("submitted");
    await expect(memberAsked).resolves.toEqual({ answers: {} });
  });

  it("lets the room owner cancel a member-asked room question (asker != owner)", async () => {
    const service = new UserQuestionService({ roomOwner: (roomId) => roomId === "room-1" ? "owner-1" : null });
    const asked = service.ask({
      sessionId: "session-2", userId: "member-1", roomId: "room-1",
      title: "Room cancel choice",
      questions: [{ id: "choice", header: "Choice", question: "Pick one?" }],
    });
    const [request] = service.listPendingForRoom("room-1");
    expect(request?.userId).toBe("member-1");
    expect(service.cancel(request!.id, "member-1")).toBe("forbidden");
    expect(service.cancel(request!.id, "someone-else")).toBe("forbidden");
    expect(service.cancel(request!.id)).toBe("forbidden");
    expect(service.listPendingForRoom("room-1")).toHaveLength(1);
    // Owner cancel must succeed (200 at the route), not 403.
    expect(service.cancel(request!.id, "owner-1")).toBe("submitted");
    await expect(asked).resolves.toBeNull();
    expect(service.cancel(request!.id, "owner-1")).toBe("answered");
    expect(service.submit(request!.id, { answers: {} }, "owner-1")).toBe("answered");
  });

  it("fails closed on room questions when owner resolution is missing, null, or throws", async () => {
    const roomQuestion = { roomId: "room-1", title: "Unresolvable room choice", questions: [{ id: "choice", header: "Choice", question: "Pick one?" }] };

    // (a) No roomOwner resolver configured at all.
    const noResolver = new UserQuestionService();
    void noResolver.ask({ sessionId: "session-3", userId: "member-1", ...roomQuestion });
    const [noResolverRequest] = noResolver.listPendingForRoom("room-1");
    expect(noResolver.submit(noResolverRequest!.id, { answers: {} }, "member-1")).toBe("forbidden");
    expect(noResolver.submit(noResolverRequest!.id, { answers: {} }, "owner-1")).toBe("forbidden");
    expect(noResolver.cancel(noResolverRequest!.id, "owner-1")).toBe("forbidden");
    expect(noResolver.submit(noResolverRequest!.id, { answers: {} })).toBe("forbidden");
    expect(noResolver.listPendingForRoom("room-1")).toHaveLength(1);

    // (b) Resolver exists but cannot resolve this room (returns null).
    const nullOwner = new UserQuestionService({ roomOwner: () => null });
    void nullOwner.ask({ sessionId: "session-4", userId: "member-1", ...roomQuestion });
    const [nullOwnerRequest] = nullOwner.listPendingForRoom("room-1");
    expect(nullOwner.submit(nullOwnerRequest!.id, { answers: {} }, "owner-1")).toBe("forbidden");
    expect(nullOwner.cancel(nullOwnerRequest!.id, "owner-1")).toBe("forbidden");
    expect(nullOwner.listPendingForRoom("room-1")).toHaveLength(1);

    // (c) Resolver throws: forbidden while it throws, request stays pending,
    // and the owner can still resolve once the lookup recovers.
    let lookupThrows = true;
    const throwing = new UserQuestionService({
      roomOwner: (roomId) => {
        if (lookupThrows) throw new Error("team service unavailable");
        return roomId === "room-1" ? "owner-1" : null;
      },
    });
    const asked = throwing.ask({ sessionId: "session-5", userId: "member-1", ...roomQuestion });
    const [throwingRequest] = throwing.listPendingForRoom("room-1");
    expect(throwing.submit(throwingRequest!.id, { answers: {} }, "owner-1")).toBe("forbidden");
    expect(throwing.cancel(throwingRequest!.id, "owner-1")).toBe("forbidden");
    expect(throwing.listPendingForRoom("room-1")).toHaveLength(1);
    lookupThrows = false;
    expect(throwing.submit(throwingRequest!.id, { answers: {} }, "owner-1")).toBe("submitted");
    await expect(asked).resolves.toEqual({ answers: {} });
  });
});

it("orders pending questions within their room by creation time", () => {
  vi.useFakeTimers();
  const service = new UserQuestionService();
  const ask = (roomId: string, time: number) => {
    vi.setSystemTime(time);
    return service.startResumable({ sessionId: "s", roomId, requestedBy: "user.ask", title: "Choice",
      questions: [{ id: "q", header: "Choice", question: "Proceed?", options: [{ label: "Yes" }] }] });
  };
  const later = ask("one", 2000);
  const other = ask("two", 1500);
  const earlier = ask("one", 1000);
  expect(service.listPendingForRoom("one").map(item => item.id)).toEqual([earlier, later]);
  for (const id of [earlier, later, other]) service.cancel(id);
});
