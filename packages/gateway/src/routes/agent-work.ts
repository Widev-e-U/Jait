import { timingSafeEqual } from "node:crypto";
import type { FastifyInstance } from "fastify";
import { z } from "zod";
import { responsibilitySchema } from "@jait/shared";
import type { ServerDeps } from "../server.js";
import type { AppConfig } from "../config.js";
import { requireAuth } from "../security/http-auth.js";
import { AgentWork, autonomyEnabled, digest } from "../services/agent-work.js";
import { AgentSources } from "../services/agent-sources.js";
import { AgentRunner, privateCompletion } from "../services/agent-runner.js";

const key = z.string().min(1).max(512);
const version = { id: key, revision: z.number().int().nonnegative() };
const mutation = z.union([
  z.object({ action: z.enum(["preview","create"]), rule: responsibilitySchema }).strict(),
  z.object({ action: z.literal("pause"), ...version, paused: z.boolean() }).strict(),
  z.object({ action: z.enum(["remove","retry"]), ...version }).strict(),
  z.object({ action: z.literal("note"), ...version, note: z.string().max(4000) }).strict(),
]);
const hook = z.object({ item: key, revision: key, timestamp: z.number().int().positive() }).strict();

export function registerAgentWork(app: FastifyInstance, config: AppConfig, deps: ServerDeps, messenger?: AgentSources["messenger"]) {
  if (!autonomyEnabled() || !deps.sqlite || !deps.userService) return;
  const store = new AgentWork(deps.sqlite);
  const sources = new AgentSources(store, deps, messenger);
  const runner = new AgentRunner(sources, privateCompletion(config, deps.userService),
    () => app.log.warn("Private agent sweep unavailable"));
  app.addHook("onListen", async () => runner.start());
  app.addHook("preClose", async () => runner.close());
  app.route<{ Params: { id: string } }>({
    url: "/api/persona-agents/:id/subscriptions", method: ["GET", "POST"], bodyLimit: 65536,
    async handler(request, reply) {
      const owner = await requireAuth(request, reply, config.jwtSecret);
      if (!owner) return;
      const user = owner.id, agent = request.params.id;
      reply.header("Cache-Control", "no-store");
      if (!store.sql("owner").get(user, agent)) return reply.status(404).send({ error: "Agent unavailable" });
      if (request.method === "GET" || request.method === "HEAD") {
        return { ...store.list(user, agent), sources: sources.available() };
      }
      const parsed = mutation.safeParse(request.body);
      if (!parsed.success) return reply.status(400).send({ error: "Invalid responsibility" });
      const body = parsed.data;
      if ("rule" in body) {
        if (!sources.allowed(user, body.rule) || !store.validate(user, agent, body.rule)) {
          return reply.status(403).send({ error: "Check source access, Jait model and team membership" });
        }
        if (body.action === "preview") return { rule: body.rule, audience: [agent, ...body.rule.peers], workspace: "general" };
        return store.create(user, agent, body.rule);
      }
      const args = [body.id, user, agent, body.revision];
      const result = body.action === "pause" ? store.sql("edit").get(Number(body.paused), ...args)
        : body.action === "note" ? store.sql("note").get(body.note, body.id, body.revision, user, agent)
        : body.action === "retry" ? store.sql("retry").get(store.clock(), body.id, body.revision, user, agent)
        : store.sql("remove").get(...args);
      if (!result) return reply.status(409).send({ error: "Work changed or unavailable" });
      return { ok: true };
    },
  });
  app.post<{ Params: { id: string } }>("/hooks/responsibilities/:id", { bodyLimit: 8192 }, async (request, reply) => {
    const input = hook.safeParse(request.body);
    const now = store.clock();
    if (!input.success || Math.abs(input.data.timestamp - now) > 300000) {
      return reply.status(400).send({ error: "Invalid event" });
    }
    const token = request.headers["x-hook-token"];
    const resource = request.params.id;
    const matched = store.atomic(() => {
      const row = store.sql("webhook").get(resource, now) as { user_id: string; secret_hash: string } | undefined;
      if (typeof token !== "string" || !row?.secret_hash ||
          !timingSafeEqual(Buffer.from(row.secret_hash), Buffer.from(digest(token)))) return false;
      store.ingest({ source: "webhook", user: row.user_id, resource, item: input.data.item, revision: input.data.revision });
      return true;
    });
    if (!matched) return reply.status(401).send({ error: "Unauthorized" });
    return { ok: true };
  });
}
