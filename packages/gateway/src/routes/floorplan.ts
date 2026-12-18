import type { FastifyInstance, FastifyReply, FastifyRequest } from "fastify";
import type { AppConfig } from "../config.js";
import type { WsControlPlane } from "../ws.js";
import type { FloorplanService } from "../services/floorplan.js";
import { requireAuth } from "../security/http-auth.js";
import { callJaitLlmCompletion, resolveJaitLlmConfig } from "../services/jait-llm.js";
import type { JaitBackend, UserService } from "../services/users.js";

export interface FloorplanRouteOptions {
  ws?: WsControlPlane;
  userService?: UserService;
}

/**
 * Routes behind the project's Floor plan tab.
 *
 * The page itself is a self-contained HTML file built by the floorplan skill
 * (`<project>/floorplan/index.html`). We serve that file with a small shim
 * that repoints its `/api/*` calls at `/api/floorplan/api/*`, so the viewer's
 * saved flows, health dismissals and "ask" bar keep working inside Jait.
 */
export function registerFloorplanRoutes(
  app: FastifyInstance,
  config: AppConfig,
  floorplan: FloorplanService,
  options: FloorplanRouteOptions = {},
): void {
  const apiPrefix = "/api/floorplan";

  const resolveProjectRoot = (reply: FastifyReply, value: unknown): string | null => {
    const projectRoot = typeof value === "string" ? value.trim() : "";
    if (!projectRoot) {
      reply.status(400).send({ error: "projectRoot is required" });
      return null;
    }
    return projectRoot;
  };

  /**
   * The viewer saves one flow at a time and deletes by id, and repaints from
   * whatever list comes back, so both verbs answer with the whole list.
   */
  const saveFlow = async (request: FastifyRequest, reply: FastifyReply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;

    const body = (request.body ?? {}) as { id?: string; flow?: { id?: string; steps?: unknown[] } };
    const saved = (await floorplan.readFlows(projectRoot)) as { flows?: unknown[] };
    const existing: unknown[] = Array.isArray(saved?.flows) ? saved.flows : [];
    const changing = body.flow?.id ?? body.id;
    const flows: unknown[] = existing.filter((flow) => (flow as { id?: string } | null)?.id !== changing);
    if (request.method === "POST" && body.flow?.id && Array.isArray(body.flow.steps)) {
      flows.push({ ...body.flow, createdAt: new Date().toISOString() });
    }
    await floorplan.writeFlows(projectRoot, { flows });
    return { flows };
  };

  /** Same shape for health findings: dismiss one, restore one, answer with all. */
  const saveDismissal = async (request: FastifyRequest, reply: FastifyReply, method: "POST" | "DELETE") => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;

    const body = (request.body ?? {}) as { id?: string };
    if (typeof body.id !== "string") {
      return reply.status(400).send({ error: "id is required" });
    }

    const existing = await floorplan.readDismissed(projectRoot);
    const dismissed = existing.filter((record) => (record as { id?: string } | null)?.id !== body.id);
    if (method === "POST") dismissed.push({ ...body, at: new Date().toISOString() });
    await floorplan.writeDismissed(projectRoot, dismissed);
    return { dismissed };
  };

  const notify = (sessionId: string | undefined, projectRoot: string, phase: string) => {    if (!options.ws || !sessionId) return;
    options.ws.sendUICommand(
      { command: "floorplan.update", data: { projectRoot, phase } },
      sessionId,
    );
  };

  // ── status ─────────────────────────────────────────────────────────
  app.get(`${apiPrefix}`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;

    return floorplan.status(projectRoot);
  });

  // ── pipeline: scan / build / refresh ───────────────────────────────
  app.post(`${apiPrefix}/scan`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const body = (request.body ?? {}) as { projectRoot?: string; sessionId?: string };
    const projectRoot = resolveProjectRoot(reply, body.projectRoot);
    if (!projectRoot) return;

    notify(body.sessionId, projectRoot, "scan");
    const result = await floorplan.scan(projectRoot);
    return { ...result, status: await floorplan.status(projectRoot) };
  });

  app.post(`${apiPrefix}/build`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const body = (request.body ?? {}) as { projectRoot?: string; claudeMd?: boolean; sessionId?: string };
    const projectRoot = resolveProjectRoot(reply, body.projectRoot);
    if (!projectRoot) return;

    notify(body.sessionId, projectRoot, "build");
    const result = await floorplan.build(projectRoot, { claudeMd: body.claudeMd });
    return { ...result, status: await floorplan.status(projectRoot) };
  });

  app.post(`${apiPrefix}/refresh`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const body = (request.body ?? {}) as { projectRoot?: string; claudeMd?: boolean; sessionId?: string };
    const projectRoot = resolveProjectRoot(reply, body.projectRoot);
    if (!projectRoot) return;

    notify(body.sessionId, projectRoot, "refresh");
    const result = await floorplan.refresh(projectRoot, { claudeMd: body.claudeMd });
    return { ...result, status: await floorplan.status(projectRoot) };
  });

  // ── the built page ─────────────────────────────────────────────────
  app.get(`${apiPrefix}/page`, async (request, reply) => {
    // An iframe cannot send an Authorization header, so the viewer page
    // accepts the session token as a query parameter and forwards it to the
    // page's own /api calls.
    const query = request.query as { projectRoot?: string; token?: string; theme?: string };
    const queryToken = typeof query.token === "string" ? query.token : "";
    if (queryToken && !request.headers.authorization) {
      request.headers.authorization = `Bearer ${queryToken}`;
    }

    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;

    const html = await floorplan.pageHtml(projectRoot, {
      apiBase: apiPrefix,
      token: (request.headers.authorization ?? "").replace(/^Bearer\s+/i, ""),
      theme: query.theme === "light" || query.theme === "dark" ? query.theme : undefined,
    });

    if (!html) {
      return reply.status(404).send({ error: "This project has no floor plan yet. Ask Jait to map it." });
    }

    return reply
      .header("content-type", "text/html; charset=utf-8")
      .header("cache-control", "no-store")
      .header(
        "content-security-policy",
        "default-src 'none'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; base-uri 'none'; frame-ancestors 'self'",
      )
      .send(html);
  });

  // ── viewer data that lives in the project ──────────────────────────
  app.get(`${apiPrefix}/api/flows`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;
    return floorplan.readFlows(projectRoot);
  });

  app.post(`${apiPrefix}/api/flows`, async (request, reply) => {
    return saveFlow(request, reply);
  });

  app.delete(`${apiPrefix}/api/flows`, async (request, reply) => {
    return saveFlow(request, reply);
  });

  app.get(`${apiPrefix}/api/health/dismissed`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;
    return { dismissed: await floorplan.readDismissed(projectRoot) };
  });

  app.post(`${apiPrefix}/api/health/dismissed`, async (request, reply) => {
    return saveDismissal(request, reply, "POST");
  });

  app.delete(`${apiPrefix}/api/health/dismissed`, async (request, reply) => {
    return saveDismissal(request, reply, "DELETE");
  });

  // The viewer's engine pill asks what is running the map. Jait is the engine,
  // and there is no companion CLI to report, so say that plainly.
  app.get(`${apiPrefix}/api/health`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    return { cli: true, engine: "jait", want: "jait", version: null, path: null };
  });

  // Download the map as one self-contained HTML file.
  app.post(`${apiPrefix}/api/export`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;

    const body = (request.body ?? {}) as { include?: unknown; flows?: unknown };
    const include = Array.isArray(body.include)
      ? body.include.filter((v): v is string => typeof v === "string")
      : [];
    const flows = Array.isArray(body.flows) ? body.flows : [];

    const exported = await floorplan.exportPage(projectRoot, include, flows);
    if (!exported) {
      return reply.status(409).send({ error: "The map has not been built yet, so there is nothing to export." });
    }
    return reply
      .header("content-type", "text/html; charset=utf-8")
      .header("content-disposition", `attachment; filename="${exported.fileName}"`)
      .send(exported.html);
  });

  app.get(`${apiPrefix}/api/status`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    return { engine: "jait", asking: true, change: false };
  });

  app.post(`${apiPrefix}/api/cancel`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    return { ok: true };
  });

  // ── ask the map ────────────────────────────────────────────────────
  app.post(`${apiPrefix}/api/ask`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;

    const body = (request.body ?? {}) as { question?: string; mode?: string; history?: Array<{ role: string; content: string }> };
    const question = (body.question ?? "").trim();
    if (!question) {
      return reply.status(400).send({ error: "question is required" });
    }

    reply.raw.writeHead(200, {
      "content-type": "text/event-stream; charset=utf-8",
      "cache-control": "no-store",
      connection: "keep-alive",
      "x-accel-buffering": "no",
    });

    const send = (event: string, data: unknown) => {
      reply.raw.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
    };

    if (body.mode === "change") {
      send("failure", {
        code: "cli_error",
        message:
          "Planning a change edits the project, so it runs in Jait chat. Ask there and the map is rebuilt for you.",
      });
      reply.raw.end();
      return;
    }

    try {
      const status = await floorplan.status(projectRoot);
      if (!status.hasMap) {
        send("failure", {
          code: "cli_error",
          message: "This project has no floor plan yet. Ask Jait to map it first.",
        });
        reply.raw.end();
        return;
      }

      send("progress", { text: "Reading the map" });
      const overview = await floorplan.query(projectRoot, "overview");
      send("progress", { text: "Thinking" });

      const userSettings = options.userService?.getSettings(authUser.id);
      const userBackend = userSettings?.jaitBackend;
      const jaitBackend: JaitBackend = (userBackend && userBackend !== "openai")
        ? userBackend
        : (config.llmProvider ?? userBackend ?? "openai");

      const llm = resolveJaitLlmConfig({
        config,
        apiKeys: userSettings?.apiKeys ?? {},
        requestedModel: userSettings?.selectedModel?.trim() ?? undefined,
        jaitBackend,
      });

      const messages = [
        { role: "system", content: ANSWER_SYSTEM_PROMPT },
        { role: "user", content: `Map overview:\n${overview}\n\nQuestion: ${question}` },
        ...(Array.isArray(body.history) ? body.history.slice(-4) : []),
      ];

      const text = await callJaitLlmCompletion(llm, messages, { maxTokens: 900, temperature: 0.2 });
      const answer = normaliseAnswer(text, question);
      send("answer", answer);
      reply.raw.end();
    } catch (error) {
      send("failure", {
        code: "cli_error",
        message: error instanceof Error ? error.message : "The map could not answer that.",
      });
      reply.raw.end();
    }
  });

  // ── live change feed ───────────────────────────────────────────────
  // The viewer subscribes to this so it can refresh when the map changes.
  // Jait rebuilds maps on request, so the stream stays open and quiet.
  app.get(`${apiPrefix}/api/events`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    reply.raw.writeHead(200, {
      "content-type": "text/event-stream; charset=utf-8",
      "cache-control": "no-store",
      connection: "keep-alive",
      "x-accel-buffering": "no",
    });
    reply.raw.write("event: ready\ndata: {}\n\n");

    const timer = setInterval(() => {
      if (!reply.raw.writableEnded) reply.raw.write(": keep-alive\n\n");
    }, 25_000);
    request.raw.on("close", () => clearInterval(timer));
  });

  // ── cloud planning ─────────────────────────────────────────────────
  // Jait plans changes in chat with the project's own agent, so the viewer's
  // cloud prompt stays off, and its buttons answer plainly instead of 404ing.
  app.get(`${apiPrefix}/api/cloud/prompt`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    return { show: false };
  });

  app.post(`${apiPrefix}/api/cloud/:action`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    return {
      show: false,
      ok: false,
      error: "Planning changes runs in Jait chat, not in the map viewer.",
    };
  });

  // ── plan undo ──────────────────────────────────────────────────────
  app.post(`${apiPrefix}/api/plan/undo`, async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as { projectRoot?: string };
    const projectRoot = resolveProjectRoot(reply, query.projectRoot);
    if (!projectRoot) return;

    const restored = await floorplan.undoPlan(projectRoot);
    if (!restored) {
      return reply.status(409).send({ ok: false, error: "There is no earlier plan to restore." });
    }
    const result = await floorplan.build(projectRoot);
    return { ok: result.ok, output: result.output };
  });
}

const ANSWER_SYSTEM_PROMPT = `You answer questions about a codebase using only the supplied map overview.
Reply with JSON and nothing else, shaped like:
{"title":"short title","answer":"markdown answer","items":["map ids you referenced"],"followups":["one or two short follow-up questions"]}
Keep the answer under 150 words, plain and concrete. Reference map ids in double brackets, for example [[module:gateway]].
If the map does not contain the answer, say so plainly rather than guessing.`;

function normaliseAnswer(text: string, question: string): Record<string, unknown> {
  const raw = text.trim().replace(/^```(?:json)?/i, "").replace(/```$/, "").trim();
  let parsed: Record<string, unknown> | null = null;
  try {
    parsed = JSON.parse(raw) as Record<string, unknown>;
  } catch {
    const start = raw.indexOf("{");
    const end = raw.lastIndexOf("}");
    if (start >= 0 && end > start) {
      try {
        parsed = JSON.parse(raw.slice(start, end + 1)) as Record<string, unknown>;
      } catch {
        parsed = null;
      }
    }
  }

  const items = Array.isArray(parsed?.items) ? (parsed?.items as unknown[]).filter((v): v is string => typeof v === "string") : [];
  const steps = Array.isArray(parsed?.steps) ? parsed?.steps : [];
  const followups = Array.isArray(parsed?.followups)
    ? (parsed?.followups as unknown[]).filter((v): v is string => typeof v === "string")
    : [];

  return {
    title: typeof parsed?.title === "string" ? parsed.title : "Answer",
    answer: typeof parsed?.answer === "string" ? parsed.answer : raw,
    items,
    steps,
    followups,
    question,
  };
}
