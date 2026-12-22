import { expect, it, vi } from "vitest";
import { personaAgentProfileSchema } from "@jait/shared";
import { loadConfig } from "../config.js";
import { openDatabase, migrateDatabase } from "../db/connection.js";
import { signAuthToken } from "../security/http-auth.js";
import { createServer } from "../server.js";
import { SessionService } from "../services/sessions.js";
import { ThreadService } from "../services/threads.js";
import { UserService } from "../services/users.js";
import * as llm from "../services/jait-llm.js";

it("scopes listeners, deduplicates hook events and handles unbound assignments without a provider session", async () => {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  const users = new UserService(db);
  const threads = new ThreadService(db);
  const owner = users.createUser("owner", "test-password");
  const config = { ...loadConfig(), logLevel: "silent", nodeEnv: "test", port: 0, wsPort: 0 };
  const headers = { authorization: "Bearer " + await signAuthToken(owner, config.jwtSecret) };
  for (const id of ["lead", "peer"]) threads.savePersonaAgent(owner.id, personaAgentProfileSchema.parse({
    id, name: id, persona: "Prepare briefs", role: id, reportsToId: id === "lead" ? null : "lead",
    avatar: "Nova", providerId: "jait", requiresApproval: true, paused: false,
    repositoryIds: [], skillIds: [], allowedTools: [], schedule: { kind: "adaptive", rules: "" },
    notificationChannels: [], notificationEvents: [],
  }));
  vi.stubEnv("JAIT_AGENT_AUTONOMY", "1");
  vi.spyOn(llm, "resolveJaitLlmConfig").mockReturnValue({} as ReturnType<typeof llm.resolveJaitLlmConfig>);
  const complete = vi.spyOn(llm, "callJaitLlmCompletion").mockResolvedValue("Here is the brief.");
  const app = await createServer(config, { db, sqlite, userService: users, threadService: threads, sessionService: new SessionService(db) });
  try {
    const url = "/api/persona-agents/lead/subscriptions";
    expect((await app.inject({ url })).statusCode).toBe(401);
    const rule = { purpose: "Prepare meeting brief", source: "webhook" };
    const create = await app.inject({ url, headers, method: "POST", payload: { action: "create", rule } });
    expect(create.statusCode).toBe(200);
    const { id, secret } = create.json();
    expect(secret).toHaveLength(64);
    const send = (token: string) => app.inject({ url: `/hooks/responsibilities/${id}`, method: "POST",
      headers: { "x-hook-token": token }, payload: { timestamp: Date.now(), item: "meeting", revision: "1" } });
    expect((await send("invalid")).statusCode).toBe(401);
    for (let i=0; i<2; i++) expect((await send(secret)).statusCode).toBe(200);
    const list = await app.inject({ url, headers });
    expect(list.body).not.toContain(secret);
    expect(list.json().work).toHaveLength(1);
    const room = await app.inject({ url: "/api/team-rooms", method: "POST", headers, payload: { agentId: "lead" } });
    const roomUrl = `/api/team-rooms/${room.json().room.id}`;
    const post = await app.inject({ url: roomUrl + "/messages", method: "POST", headers,
      payload: { content: "Prepare a brief", clientKey: "brief", recipientIds: ["peer"] } });
    expect(post.statusCode).toBe(201);
    await vi.waitFor(async () => {
      const [delivery] = (await app.inject({ url: roomUrl, headers })).json().deliveries;
      expect(delivery).toMatchObject({ status: "completed" });
      expect(threads.getById(delivery.sessionId)).toMatchObject({ workingDirectory: null, providerSessionId: null });
    });
    expect(complete).toHaveBeenCalledOnce();
  } finally {
    await app.close(); sqlite.close(); vi.restoreAllMocks(); vi.unstubAllEnvs();
  }
});
