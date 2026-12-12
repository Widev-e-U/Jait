import Fastify from "fastify";
import { describe, expect, it } from "vitest";
import { loadConfig } from "../config.js";
import { signAuthToken } from "../security/http-auth.js";
import { UserQuestionService } from "../services/user-questions.js";
import { registerUserQuestionRoutes } from "./user-questions.js";

const testConfig = { ...loadConfig(), jwtSecret: "route-test-secret-0123456789" };

async function setup() {
  const app = Fastify();
  const service = new UserQuestionService({
    roomOwner: (roomId) => (roomId === "room-1" ? "owner-1" : null),
  });
  registerUserQuestionRoutes(app, testConfig as never, service);
  await app.ready();
  const owner = { authorization: `Bearer ${await signAuthToken({ id: "owner-1", username: "owner" }, testConfig.jwtSecret)}` };
  const member = { authorization: `Bearer ${await signAuthToken({ id: "member-1", username: "member" }, testConfig.jwtSecret)}` };
  const intruder = { authorization: `Bearer ${await signAuthToken({ id: "intruder-1", username: "intruder" }, testConfig.jwtSecret)}` };
  return { app, service, owner, member, intruder };
}

function askRoomQuestion(service: UserQuestionService) {
  void service.ask({
    sessionId: "session-1",
    // #271 core path: a team member asks, the room owner answers. The
    // fixture must keep asker != owner or the isForbidden ordering bug hides.
    userId: "member-1",
    requestedBy: "user.ask",
    title: "Ship it?",
    roomId: "room-1",
    questions: [{ id: "ship", header: "Ship", question: "Ship now?" }],
  });
  const [request] = service.listPendingForRoom("room-1");
  if (!request) throw new Error("expected a pending room question");
  return request;
}

describe("user-question routes (#271)", () => {
  it("returns 401 without auth on submit and cancel", async () => {
    const { app, service } = await setup();
    const request = askRoomQuestion(service);
    const submit = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/submit`,
      payload: { answers: { ship: { selected: ["yes"], freeText: null, skipped: false } } },
    });
    const cancel = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/cancel`,
    });
    expect(submit.statusCode).toBe(401);
    expect(cancel.statusCode).toBe(401);
    await app.close();
  });

  it("returns 403 when a non-owner submits or cancels a room question", async () => {
    const { app, service, intruder, member } = await setup();
    const request = askRoomQuestion(service);
    // #271 regression: the asker (member-1) is not the room owner — even
    // though request.userId === member, only the owner may answer/cancel.
    const memberSubmit = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/submit`,
      headers: member,
      payload: { answers: { ship: { selected: ["yes"], freeText: null, skipped: false } } },
    });
    const memberCancel = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/cancel`,
      headers: member,
    });
    expect(memberSubmit.statusCode).toBe(403);
    expect(memberCancel.statusCode).toBe(403);
    expect(service.listPendingForRoom("room-1")).toHaveLength(1);
    const submit = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/submit`,
      headers: intruder,
      payload: { answers: { ship: { selected: ["yes"], freeText: null, skipped: false } } },
    });
    const cancel = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/cancel`,
      headers: intruder,
    });
    expect(submit.statusCode).toBe(403);
    expect(cancel.statusCode).toBe(403);
    expect(service.listPendingForRoom("room-1")).toHaveLength(1);
    await app.close();
  });

  it("returns 200 for the owner, then 409 on a second resolution attempt", async () => {
    const { app, service, owner } = await setup();
    // Asker is member-1 (see askRoomQuestion); owner-1 must get 200, not 403.
    const request = askRoomQuestion(service);
    const submit = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/submit`,
      headers: owner,
      payload: { answers: { ship: { selected: ["yes"], freeText: null, skipped: false } } },
    });
    expect(submit.statusCode).toBe(200);
    const again = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/submit`,
      headers: owner,
      payload: { answers: { ship: { selected: ["no"], freeText: null, skipped: false } } },
    });
    const cancelAgain = await app.inject({
      method: "POST",
      url: `/api/user-questions/requests/${request.id}/cancel`,
      headers: owner,
    });
    expect(again.statusCode).toBe(409);
    expect(cancelAgain.statusCode).toBe(409);
    await app.close();
  });
});
