import type { FastifyInstance } from "fastify";
import type { AppConfig } from "../config.js";
import { requireAuth } from "../security/http-auth.js";
import type { SecretInputService } from "../services/secret-input.js";
import type { UserSecretService } from "../services/user-secrets.js";

export function registerSecretRoutes(
  app: FastifyInstance,
  config: AppConfig,
  secretInput: SecretInputService,
  userSecrets?: UserSecretService,
): void {
  app.get("/api/secrets/requests", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as { sessionId?: string };
    return {
      requests: secretInput.listPending(
        typeof query.sessionId === "string" ? query.sessionId : undefined,
        authUser.id,
      ),
    };
  });

  app.post("/api/secrets/requests/:id/submit", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = (request.body ?? {}) as Record<string, unknown>;
    const pending = secretInput.listPending(undefined, authUser.id).find((item) => item.id === id);
    if (!pending) return reply.status(404).send({ error: "Secret request not found" });
    let value = typeof body.value === "string" ? body.value : "";
    if (body.useSaved === true) {
      const saved = userSecrets?.list(authUser.id, pending.secretType).find((item) =>
        item.id === pending.savedSecretId && item.key === pending.secretKey);
      if (!saved || value) return reply.status(400).send({ error: "Saved secret is unavailable for this request" });
      try {
        value = userSecrets?.getValue(authUser.id, saved.type, saved.key) ?? "";
      } catch {
        return reply.status(400).send({ error: "Saved secret is unavailable for this request" });
      }
    }
    if (!value) return reply.status(400).send({ error: "Secret value is required" });
    if (pending.requestedBy === "file.write_secret" && (value.length > 8192 || /[\x00-\x1f\x7f]/.test(value))) {
      return reply.status(400).send({ error: "Enter a single-line API key of up to 8192 characters" });
    }
    if (body.useSaved !== true && body.remember === true && pending?.rememberable && pending.secretType && pending.secretKey && userSecrets) {
      userSecrets.save({
        userId: authUser.id,
        type: pending.secretType,
        key: pending.secretKey,
        label: pending.rememberLabel || pending.prompt || pending.title,
        value,
      });
    }
    const ok = secretInput.submit(id, value, authUser.id);
    if (!ok) return reply.status(404).send({ error: "Secret request not found" });
    return { ok: true };
  });

  app.post("/api/secrets/requests/:id/cancel", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const ok = secretInput.cancel(id, authUser.id);
    if (!ok) return reply.status(404).send({ error: "Secret request not found" });
    return { ok: true };
  });

  app.get("/api/secrets", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!userSecrets) return reply.status(503).send({ error: "Secret store is unavailable" });
    const query = request.query as Record<string, unknown>;
    const type = typeof query.type === "string" && query.type.trim() ? query.type.trim() : undefined;
    return { secrets: userSecrets.list(authUser.id, type) };
  });

  app.post("/api/secrets", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!userSecrets) return reply.status(503).send({ error: "Secret store is unavailable" });
    const body = (request.body ?? {}) as Record<string, unknown>;
    const type = typeof body.type === "string" ? body.type : "";
    const key = typeof body.key === "string" ? body.key : "";
    const label = typeof body.label === "string" ? body.label : "";
    const value = typeof body.value === "string" ? body.value : "";
    if (!type || !key || !label || !value) {
      return reply.status(400).send({ error: "type, key, label, and value are required" });
    }
    const secret = userSecrets.save({ userId: authUser.id, type, key, label, value });
    return reply.status(201).send({ secret });
  });

  app.delete<{ Params: { id: string } }>("/api/secrets/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (!userSecrets) return reply.status(503).send({ error: "Secret store is unavailable" });
    const ok = userSecrets.delete(request.params.id, authUser.id);
    if (!ok) return reply.status(404).send({ error: "Secret not found" });
    return { ok: true };
  });
}
