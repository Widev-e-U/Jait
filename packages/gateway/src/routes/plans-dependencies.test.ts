import Fastify from "fastify";
import { describe, expect, it } from "vitest";
import { loadConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { registerPlanRoutes } from "./plans.js";
import { RepositoryService } from "../services/repositories.js";
import { PlanService, unmetDependencies, type PlanTask } from "../services/plans.js";
import { signAuthToken } from "../security/http-auth.js";

function task(id: string, status: PlanTask["status"], dependsOn?: string[]): PlanTask {
  return { id, title: id, description: id, status, ...(dependsOn ? { dependsOn } : {}) } as PlanTask;
}

describe("unmetDependencies", () => {
  it("lists dependencies that have not completed", () => {
    const tasks = [task("a", "approved"), task("b", "completed"), task("c", "approved", ["a", "b"])];
    expect(unmetDependencies(tasks[2]!, tasks)).toEqual(["a"]);
    expect(unmetDependencies(tasks[0]!, tasks)).toEqual([]);
    expect(unmetDependencies(task("d", "approved", ["missing"]), tasks)).toEqual(["missing"]);
  });
});

describe("standalone plan task threads respect dependencies", () => {
  it("refuses to start a task before its dependencies complete", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-jwt-secret", logLevel: "silent" };
    const repoService = new RepositoryService(db);
    const planService = new PlanService(db);
    registerPlanRoutes(app, config, { planService, repoService });

    const repo = repoService.create({ userId: "user-1", name: "repo", localPath: process.cwd() });
    const plan = planService.create({
      repoId: repo.id,
      userId: "user-1",
      title: "Ordered plan",
      tasks: [task("write-a", "approved"), task("write-b", "approved", ["write-a"])],
    });
    const token = await signAuthToken({ id: "user-1", username: "user-1-name" }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };

    const blocked = await app.inject({
      method: "POST",
      url: `/api/plans/${plan.id}/tasks/write-b/start`,
      headers,
    });
    expect(blocked.statusCode).toBe(409);
    expect(blocked.json().error).toContain("write-a");
    expect(planService.getById(plan.id)!.tasks[1]!.status).toBe("approved");

    const startAll = await app.inject({ method: "POST", url: `/api/plans/${plan.id}/start`, headers });
    expect(startAll.statusCode).toBe(200);
    expect(startAll.json().tasks.map((t: PlanTask) => t.id)).toEqual(["write-a"]);

    const ready = await app.inject({
      method: "POST",
      url: `/api/plans/${plan.id}/tasks/write-a/start`,
      headers,
    });
    expect(ready.statusCode).toBe(200);

    planService.updateTask(plan.id, "write-a", { status: "completed" });
    const unblocked = await app.inject({
      method: "POST",
      url: `/api/plans/${plan.id}/tasks/write-b/start`,
      headers,
    });
    expect(unblocked.statusCode).toBe(200);

    await app.close();
    sqlite.close();
  });
});
