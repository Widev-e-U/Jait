import Fastify from "fastify";
import { describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { matchesCronMinute, SchedulerService } from "../scheduler/service.js";
import { signAuthToken } from "../security/http-auth.js";
import { registerJobRoutes } from "./jobs.js";
import { ThreadService } from "../services/threads.js";

async function authHeader(jwtSecret: string, userId: string) {
  const token = await signAuthToken({ id: userId, username: `${userId}-name` }, jwtSecret);
  return { authorization: `Bearer ${token}` };
}

describe("job routes", () => {
  it("detaches deleted schedules without losing tasks or restoring stale links on a model change", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const agents = new ThreadService(db);
    const owner = "agent-owner";
    const onProfilesChanged = vi.fn();
    const scheduler = new SchedulerService({ db, executeTool: vi.fn(), onProfilesChanged });
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);
    try {
      const create = (name: string) => scheduler.create({
        userId: owner, name, cron: "30 8 * * *", toolName: "thread.control",
        input: { action: "create", personaAgentId: "james", prompt: name }, enabled: false,
      });
      const morning = create("Morning");
      const other = create("Other");
      const task = { id: "briefing", name: "Morning", prompt: "Check news", repositoryId: "repo" };
      const keep = { id: "other", name: "Other", prompt: "Check mail", jobId: other.id, cron: other.cron };
      const schedule = { kind: "adaptive", rules: "Check daily" };
      const stale = agents.savePersonaAgent(owner, {
        id: "james", providerId: "jait", schedule,
        tasks: [{ ...task, jobId: morning.id, cron: morning.cron }, keep],
      });
      const remove = async (user: string) => app.inject({
        method: "DELETE", url: `/api/jobs/${morning.id}`, headers: await authHeader(config.jwtSecret, user),
      });
      expect((await remove("someone-else")).statusCode).toBe(404);
      expect(agents.getPersonaAgent("james", owner)).toEqual(stale);
      expect(onProfilesChanged).not.toHaveBeenCalled();

      expect((await remove(owner)).statusCode).toBe(204);
      const tasks = [{ ...task, cron: "" }, keep];
      expect(agents.getPersonaAgent("james", owner)?.tasks).toEqual(tasks);
      expect(onProfilesChanged).toHaveBeenCalledExactlyOnceWith(owner);
      const saved = agents.savePersonaAgent(owner, { ...stale, model: "new-model" });
      expect(saved).toMatchObject({ model: "new-model", schedule });
      expect(saved.tasks).toEqual(tasks);
      expect(scheduler.get(morning.id)).toBeNull();
      expect(scheduler.get(other.id)).toEqual(other);
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("creates and triggers agent_task automations as isolated delivery threads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, data: { content: "done" } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const headers = await authHeader(config.jwtSecret, "agent-user");

    const createResponse = await app.inject({
      method: "POST",
      url: "/api/jobs",
      headers,
      payload: {
        name: "daily codex automation",
        cron_expression: "0 9 * * *",
        job_type: "agent_task",
        description: "create daily summary",
        prompt: "Lies den Repo-Status und schreibe ein Daily.",
        provider: "codex",
        model: "gpt-5-codex",
        payload: { allowedTools: "file.list,file.read", title: "fixed cron title", personaAgentId: "agent-1", skillIds: ["research"], runtimeMode: "supervised" },
      },
    });

    expect(createResponse.statusCode).toBe(201);
    const created = createResponse.json() as { id: string; tool_name: string; prompt: string | null; payload: Record<string, unknown> | null };
    expect(created.tool_name).toBe("thread.control");
    expect(created.prompt).toBe("Lies den Repo-Status und schreibe ein Daily.");
    expect(created.payload).not.toHaveProperty("title");

    const triggerResponse = await app.inject({
      method: "POST",
      url: `/api/jobs/${created.id}/trigger`,
      headers,
    });

    expect(triggerResponse.statusCode).toBe(200);
    expect(executeTool).toHaveBeenCalledOnce();
    expect(executeTool.mock.calls[0]?.[0]).toMatchObject({
      toolName: "thread.control",
      input: {
        action: "create",
        kind: "delivery",
        prompt: "Lies den Repo-Status und schreibe ein Daily.",
        providerId: "codex",
        personaAgentId: "agent-1",
        skillIds: ["research"],
        runtimeMode: "supervised",
        start: true,
        detach: true,
      },
    });
    expect((executeTool.mock.calls[0]?.[0] as { input?: Record<string, unknown> }).input).not.toHaveProperty("title");

    const clearedModel = await app.inject({
      method: "PATCH", url: `/api/jobs/${created.id}`, headers,
      payload: { model: null },
    });
    expect(clearedModel.statusCode).toBe(200);
    expect(clearedModel.json()).toMatchObject({ model: null });

    await app.close();
    sqlite.close();
  });

  it("runs an owner's saved agent task after editing or re-enabling it without a separate review", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const owner = "agent-owner";
    const agents = new ThreadService(db);
    agents.savePersonaAgent(owner, { id: "james", name: "James", providerId: "codex" });
    agents.savePersonaAgent("another-owner", { id: "foreign-agent", name: "Other", providerId: "codex" });
    const executeTool = vi.fn(async () => ({ ok: true, message: "started" }));
    const scheduler = new SchedulerService({ db, executeTool });
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);
    const headers = await authHeader(config.jwtSecret, owner);

    const job = scheduler.create({
      userId: owner,
      name: "Morning briefing",
      cron: "30 8 * * *",
      toolName: "thread.control",
      input: { action: "create", personaAgentId: "james", prompt: "Morning report", start: true },
      enabled: false,
    });
    const url = `/api/jobs/${job.id}`;
    const save = (payload: Record<string, unknown>) => app.inject({ method: "PATCH", url, headers, payload });

    try {
      expect(scheduler.getReview(job)).toBeDefined();
      const restored = await save({ enabled: true });
      expect(restored.statusCode).toBe(200);
      expect(restored.json()).toMatchObject({ enabled: true });
      expect(restored.json()).not.toHaveProperty("execution_review");

      const edited = await save({ cron_expression: "0 9 * * *", prompt: "Updated report" });
      expect(edited.statusCode).toBe(200);
      expect(edited.json()).not.toHaveProperty("execution_review");
      await scheduler.tick(new Date("2026-12-13T09:00:00Z"));
      expect(executeTool).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
        ownerApproved: true,
        input: expect.objectContaining({ personaAgentId: "james", prompt: "Updated report" }),
      }));
      expect(scheduler.listRuns(job.id)[0]).toMatchObject({ status: "completed", triggeredBy: "schedule" });

      const toolEdit = scheduler.update(job.id, { cron: "0 10 * * *" }, owner);
      expect(scheduler.getReview(toolEdit!)).toBeDefined();
      const foreign = await save({ payload: { personaAgentId: "foreign-agent" } });
      expect(foreign.json()).toHaveProperty("execution_review");
      const generic = await save({ payload: {} });
      expect(generic.json()).toHaveProperty("execution_review");
      const rawTool = await save({ job_type: "system_job", payload: { command: "file.write", args: { action: "create", personaAgentId: "james" } } });
      expect(rawTool.json()).toHaveProperty("execution_review");
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("rejects agent_task automations without prompt", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, data: { handled: true } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const headers = await authHeader(config.jwtSecret, "agent-user");

    const createResponse = await app.inject({
      method: "POST",
      url: "/api/jobs",
      headers,
      payload: {
        name: "broken agent task",
        cron_expression: "* * * * *",
        job_type: "agent_task",
      },
    });

    expect(createResponse.statusCode).toBe(400);
    expect(createResponse.json()).toMatchObject({ detail: "prompt is required for agent_task" });

    await app.close();
    sqlite.close();
  });

  it("creates, triggers and lists runs for authenticated automation jobs", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, data: { handled: true } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const headers = await authHeader(config.jwtSecret, "user-1");

    const createResponse = await app.inject({
      method: "POST",
      url: "/api/jobs",
      headers,
      payload: {
        name: "status automation",
        cron_expression: "* * * * *",
        job_type: "system_job",
        payload: {
          command: "gateway_status",
          args: { source: "tests" },
        },
      },
    });

    expect(createResponse.statusCode).toBe(201);
    const created = createResponse.json() as { id: string; tool_name: string };
    expect(created.tool_name).toBe("gateway.status");

    const triggerResponse = await app.inject({
      method: "POST",
      url: `/api/jobs/${created.id}/trigger`,
      headers,
    });
    expect(triggerResponse.statusCode).toBe(200);
    expect(executeTool).toHaveBeenCalledOnce();

    const runsResponse = await app.inject({
      method: "GET",
      url: `/api/jobs/${created.id}/runs`,
      headers,
    });
    expect(runsResponse.statusCode).toBe(200);
    const runsPayload = runsResponse.json() as { total: number; items: Array<{ status: string }> };
    expect(runsPayload.total).toBe(1);
    expect(runsPayload.items[0]?.status).toBe("completed");
    const run = triggerResponse.json() as { id: string };
    const exactRunUrl = `/api/jobs/${created.id}/runs/${run.id}`;
    const exactRun = await app.inject({ method: "GET", url: exactRunUrl, headers });
    expect(exactRun.statusCode).toBe(200);
    expect(exactRun.json()).toMatchObject({ id: run.id, status: "completed" });
    const foreignHeaders = await authHeader(config.jwtSecret, "user-2");
    expect((await app.inject({ method: "GET", url: exactRunUrl, headers: foreignHeaders })).statusCode).toBe(404);


    await app.close();
    sqlite.close();
  });

  it("lists persisted runs created by scheduled ticks", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, message: "scheduled", data: { handled: true } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const headers = await authHeader(config.jwtSecret, "user-1");
    const job = scheduler.create({
      userId: "user-1",
      name: "scheduled status automation",
      cron: "* * * * *",
      toolName: "gateway.status",
      input: {},
      sessionId: "default",
      projectRoot: process.cwd(),
    });

    await scheduler.tick(new Date("2026-05-12T12:34:00.000Z"));

    const runsResponse = await app.inject({
      method: "GET",
      url: `/api/jobs/${job.id}/runs`,
      headers,
    });

    expect(runsResponse.statusCode).toBe(200);
    const runsPayload = runsResponse.json() as {
      total: number;
      items: Array<{ status: string; triggered_by: string; result: string | null }>;
    };
    expect(runsPayload.total).toBe(1);
    expect(runsPayload.items[0]).toMatchObject({
      status: "completed",
      triggered_by: "schedule",
      result: JSON.stringify({ handled: true }),
    });

    await app.close();
    sqlite.close();
  });

  it("allows toggling enabled on an agent_task without re-validating the prompt", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, data: { handled: true } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const headers = await authHeader(config.jwtSecret, "agent-user");

    const created = scheduler.create({
      userId: "agent-user",
      name: "legacy agent automation",
      cron: "0 9 * * *",
      toolName: "thread.control",
      input: {
        __jaitJobMeta: { jobType: "agent_task" },
      },
      sessionId: "default",
      projectRoot: process.cwd(),
    });

    const disableResponse = await app.inject({
      method: "PATCH",
      url: `/api/jobs/${created.id}`,
      headers,
      payload: { enabled: false },
    });

    expect(disableResponse.statusCode).toBe(200);
    expect(disableResponse.json()).toMatchObject({ enabled: false });

    const enableResponse = await app.inject({
      method: "PATCH",
      url: `/api/jobs/${created.id}`,
      headers,
      payload: { enabled: true },
    });

    expect(enableResponse.statusCode).toBe(200);
    expect(enableResponse.json()).toMatchObject({ enabled: true });

    await app.close();
    sqlite.close();
  });

  it("does not allow one user to trigger another user's job", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, data: { handled: true } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const userOneHeaders = await authHeader(config.jwtSecret, "user-1");
    const userTwoHeaders = await authHeader(config.jwtSecret, "user-2");

    const createResponse = await app.inject({
      method: "POST",
      url: "/api/jobs",
      headers: userOneHeaders,
      payload: {
        name: "private automation",
        cron_expression: "* * * * *",
        payload: { command: "gateway.status", args: {} },
      },
    });

    expect(createResponse.statusCode).toBe(201);
    const created = createResponse.json() as { id: string };

    const triggerAsOtherUser = await app.inject({
      method: "POST",
      url: `/api/jobs/${created.id}/trigger`,
      headers: userTwoHeaders,
    });

    expect(triggerAsOtherUser.statusCode).toBe(404);
    expect(executeTool).not.toHaveBeenCalled();

    await app.close();
    sqlite.close();
  });

  it("serves agent-created thread.control jobs as editable agent_task with prompt, provider and model", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, data: { handled: true } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const headers = await authHeader(config.jwtSecret, "agent-user");

    // Simulate a job created by the agent via cron.add: tool_name + input only,
    // with no explicit prompt/provider/model columns.
    scheduler.create({
      userId: "agent-user",
      name: "Duplication check",
      cron: "0 6 * * *",
      toolName: "thread.control",
      input: {
        action: "create",
        kind: "delivery",
        detach: true,
        start: true,
        title: "Duplication check",
        prompt: "Check for duplicated memories and clean them up.",
        providerId: "claude-code",
        model: "claude-opus-4-6",
      },
    });

    const listResponse = await app.inject({ method: "GET", url: "/api/jobs", headers });
    expect(listResponse.statusCode).toBe(200);
    const listed = (listResponse.json() as { items: Array<Record<string, unknown>> }).items
      .find((job) => job.name === "Duplication check");
    expect(listed).toMatchObject({
      job_type: "agent_task",
      prompt: "Check for duplicated memories and clean them up.",
      provider: "claude-code",
      model: "claude-opus-4-6",
    });

    const detailResponse = await app.inject({ method: "GET", url: `/api/jobs/${listed?.id}`, headers });
    expect(detailResponse.statusCode).toBe(200);
    expect(detailResponse.json()).toMatchObject({
      job_type: "agent_task",
      prompt: "Check for duplicated memories and clean them up.",
      provider: "claude-code",
      model: "claude-opus-4-6",
    });

    await app.close();
    sqlite.close();
  });

  it("serves agent.spawn jobs with an incomplete __jaitJobMeta blob as editable agent_task with prompt", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const executeTool = vi.fn(async () => ({ ok: true, data: { handled: true } }));
    const scheduler = new SchedulerService({ db, executeTool });

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret" };
    registerJobRoutes(app, config, scheduler);

    const headers = await authHeader(config.jwtSecret, "agent-user");

    // Regression: cron.add (agent.spawn path) persists a __jaitJobMeta blob
    // that carries jobType/model/timeZone but NOT the prompt, which lives at
    // the top level of the input. The blob must not shadow the inferred
    // prompt/provider fields, otherwise the edit modal shows no prompt.
    scheduler.create({
      userId: "agent-user",
      name: "jade-code-duplication-audit",
      cron: "0 */2 * * *",
      toolName: "agent.spawn",
      input: {
        __jaitJobMeta: {
          jobType: "agent_task",
          model: "deepseek-v4-flash:0731-cloud",
          timeZone: "UTC",
        },
        prompt: "Audit the entire project for code duplication. Work in /home/jakob/jait.",
      },
    });

    const listResponse = await app.inject({ method: "GET", url: "/api/jobs", headers });
    expect(listResponse.statusCode).toBe(200);
    const listed = (listResponse.json() as { items: Array<Record<string, unknown>> }).items
      .find((job) => job.name === "jade-code-duplication-audit");
    expect(listed).toMatchObject({
      job_type: "agent_task",
      prompt: "Audit the entire project for code duplication. Work in /home/jakob/jait.",
      model: "deepseek-v4-flash:0731-cloud",
    });

    const detailResponse = await app.inject({ method: "GET", url: `/api/jobs/${listed?.id}`, headers });
    expect(detailResponse.statusCode).toBe(200);
    expect(detailResponse.json()).toMatchObject({
      job_type: "agent_task",
      prompt: "Audit the entire project for code duplication. Work in /home/jakob/jait.",
      model: "deepseek-v4-flash:0731-cloud",
    });

    await app.close();
    sqlite.close();
  });

  it("matches daily jobs in their configured timezone", () => {
    const instant = new Date("2026-07-31T05:00:00.000Z");
    expect(matchesCronMinute("0 7 * * *", instant, "Europe/Berlin")).toBe(true);
    expect(matchesCronMinute("0 7 * * *", instant, "UTC")).toBe(false);
    expect(matchesCronMinute("0 7 * * *", instant, "Invalid/Timezone")).toBe(false);
  });
});


describe("job schedule validation", () => {
  it("returns 400 for invalid creates and leaves a job unchanged after invalid edits", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const scheduler = new SchedulerService({ db, executeTool: async () => ({ ok: true }) });
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "schedule-validation-secret" };
    registerJobRoutes(app, config, scheduler);
    const headers = await authHeader(config.jwtSecret, "schedule-owner");
    try {
      for (const cron of ["not-a-cron", "60 * * * *", "*/0 * * * *", "0junk 9 * * *"]) {
        const result = await app.inject({ method: "POST", url: "/api/jobs", headers, payload: { name: "Invalid review", cron_expression: cron, enabled: false } });
        expect(result.statusCode).toBe(400);
        expect(result.json().detail).toMatch(/cron/i);
      }
      expect(scheduler.list("schedule-owner")).toHaveLength(0);
      const created = await app.inject({ method: "POST", url: "/api/jobs", headers, payload: { name: "Weekly review", cron_expression: "0 9 * * 1", enabled: false } });
      expect(created.statusCode).toBe(201);
      const id = created.json().id;
      for (const cron of ["not-a-cron", "", 123, null]) {
        const result = await app.inject({ method: "PATCH", url: `/api/jobs/${id}`, headers, payload: { name: "Changed", cron_expression: cron, enabled: true } });
        expect(result.statusCode).toBe(400);
        expect(scheduler.get(id)).toMatchObject({ name: "Weekly review", cron: "0 9 * * 1", enabled: false });
      }
    } finally {
      await app.close();
      sqlite.close();
    }
  });
});
