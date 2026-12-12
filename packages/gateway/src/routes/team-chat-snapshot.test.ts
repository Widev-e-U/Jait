import Fastify from "fastify";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { personaAgentProfileSchema } from "@jait/shared";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { loadConfig } from "../config.js";
import { signAuthToken } from "../security/http-auth.js";
import { UserService } from "../services/users.js";
import { SessionService } from "../services/sessions.js";
import { ThreadService } from "../services/threads.js";
import { TeamChatService } from "../services/team-chat.js";
import { registerTeamChatRoutes } from "./team-chat.js";

describe("team-room snapshot questions (#271)", () => {
  let opened: Awaited<ReturnType<typeof openDatabase>>;
  let app: ReturnType<typeof Fastify>;
  let roomId: string;
  let headers: { authorization: string };
  let outsiderHeaders: { authorization: string };

  beforeEach(async () => {
    opened = await openDatabase(":memory:"); migrateDatabase(opened.sqlite);
    const config = { ...loadConfig(), jwtSecret: "snapshot-test-secret-0123456789" };
    const users = new UserService(opened.db);
    const sessions = new SessionService(opened.db);
    const threads = new ThreadService(opened.db);
    const owner = users.createUser("owner-one", "test-password-1");
    const outsider = users.createUser("outsider-one", "test-password-2");
    for (const [id, reportsToId] of [["Scrum", null], ["Developer", "Scrum"]] as const) {
      threads.savePersonaAgent(owner.id, personaAgentProfileSchema.parse({
        id, name: id, reportsToId, persona: "Handle " + id + " work.", avatar: "Nova", providerId: "codex",
        repositoryIds: [], skillIds: [], allowedTools: [], requiresApproval: true, paused: false,
        schedule: { kind: "adaptive", rules: "" }, notificationChannels: [], notificationEvents: [],
      }));
    }
    const service = new TeamChatService(opened.db, sessions, threads);
    roomId = service.createRoom(owner.id, { name: "Crew", memberIds: ["Developer"] }).id;
    const pending = [{ id: "q-1", roomId, title: "Ship it?", questions: [] }];
    app = Fastify();
    registerTeamChatRoutes(app, config, service, opened.db, users, threads, undefined, {
      listPendingForRoom: (id: string) => pending.filter(question => question.roomId === id),
    });
    await app.ready();
    headers = { authorization: "Bearer " + await signAuthToken({ id: owner.id, username: owner.username }, config.jwtSecret) };
    outsiderHeaders = { authorization: "Bearer " + await signAuthToken({ id: outsider.id, username: outsider.username }, config.jwtSecret) };
  });
  afterEach(async () => { await app.close(); opened.sqlite.close(); });

  it("includes pending room questions in the full snapshot", async () => {
    const res = await app.inject({ method: "GET", url: `/api/team-rooms/${roomId}`, headers });
    expect(res.statusCode).toBe(200);
    expect(res.json().questions.map((question: { id: string }) => question.id)).toEqual(["q-1"]);
  });

  it("includes pending room questions in the paged snapshot", async () => {
    const res = await app.inject({ method: "GET", url: `/api/team-rooms/${roomId}?limit=2`, headers });
    expect(res.statusCode).toBe(200);
    expect(res.json().questions.map((question: { id: string }) => question.id)).toEqual(["q-1"]);
  });

  it("returns 404 to a non-member instead of leaking room questions", async () => {
    const res = await app.inject({ method: "GET", url: `/api/team-rooms/${roomId}`, headers: outsiderHeaders });
    expect(res.statusCode).toBe(404);
  });
});
