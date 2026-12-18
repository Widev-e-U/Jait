#!/usr/bin/env node
// Loopback OpenAI-compatible streaming provider for capacity measurements.
//
// Unlike tooling/smoke/mock-model.mjs this provider holds every streaming turn open at a
// configurable barrier until the requested number of provider streams are in flight. That makes
// "500 overlapping turns" an observed fact rather than 500 sequential completions. It deliberately
// has no production dependencies and does not act as the gateway.
//
// Usage:
//   CAPACITY_TARGET=500 CAPACITY_HOLD_MS=1000 node capacity-provider.mjs <address-file> [request-log]
//
// Environment:
//   CAPACITY_TARGET   number of simultaneously open streaming requests before release (default 1)
//   CAPACITY_HOLD_MS  how long to hold all streams after the barrier opens (default 0)
//   CAPACITY_BARRIER_TIMEOUT_MS  release a stage that cannot reach its target (default 30000)
//   CAPACITY_MODEL    advertised model id (default capacity-model)
//
// Control routes (loopback only):
//   GET  /control/stats   observed target, active, peakActive, completions, barrierOpened, timedOut
//   POST /control/reset   clear counters for the next stage; JSON body {"target": N} sets its barrier
import { appendFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";

const [addressFile, requestLog] = process.argv.slice(2);
if (!addressFile) {
  console.error("usage: capacity-provider.mjs <address-file> [request-log]");
  process.exit(2);
}

const MODEL = process.env.CAPACITY_MODEL || "capacity-model";
const target = positiveInt(process.env.CAPACITY_TARGET || "1", "CAPACITY_TARGET");
const holdMs = nonNegativeInt(process.env.CAPACITY_HOLD_MS || "0", "CAPACITY_HOLD_MS");
const barrierTimeoutMs = positiveInt(
  process.env.CAPACITY_BARRIER_TIMEOUT_MS || "30000",
  "CAPACITY_BARRIER_TIMEOUT_MS",
);

let barrierWaiters = new Set();
let stats;
resetStats();

function resetStats(stageTarget = target) {
  stats = {
    target: positiveInt(stageTarget, "stage target"),
    active: 0,
    peakActive: 0,
    started: 0,
    completions: 0,
    aborted: 0,
    barrierOpened: false,
    timedOut: false,
    hold_ms: holdMs,
  };
  barrierWaiters = new Set();
}

function positiveInt(raw, name) {
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 1) throw new Error(`${name} must be a positive integer`);
  return value;
}

function nonNegativeInt(raw, name) {
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 0) throw new Error(`${name} must be a non-negative integer`);
  return value;
}

function newestUserText(body) {
  const messages = Array.isArray(body?.messages) ? body.messages : [];
  const message = messages.findLast((entry) => entry?.role === "user") ?? {};
  const { content } = message;
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    return content.map((part) => (typeof part === "string" ? part : (part?.text ?? ""))).join("");
  }
  return "";
}

// The driver sends a stable session marker in the user message. Echoing it lets the driver prove
// that each HTTP response belongs to its own session instead of merely completing.
function sessionMarker(text) {
  return /\[capacity-session:([A-Za-z0-9._-]+)\]/.exec(text)?.[1] ?? "unknown";
}

function chunk(delta, finish) {
  return {
    id: "chatcmpl-capacity",
    object: "chat.completion.chunk",
    created: Math.floor(Date.now() / 1000),
    model: MODEL,
    choices: [{ index: 0, delta, finish_reason: finish ?? null }],
  };
}

async function readBody(request) {
  const parts = [];
  for await (const part of request) parts.push(part);
  const raw = Buffer.concat(parts).toString("utf8");
  try {
    return raw ? JSON.parse(raw) : {};
  } catch {
    return { unparsed: raw };
  }
}

function openBarrierIfReady() {
  if (stats.barrierOpened || stats.active < stats.target) return;
  stats.barrierOpened = true;
  for (const release of [...barrierWaiters]) release(true);
}

function barrierPromise() {
  if (stats.barrierOpened) return Promise.resolve(true);
  return new Promise((resolve) => {
    let settled = false;
    const finish = (opened) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      barrierWaiters.delete(finish);
      resolve(opened);
    };
    const timer = setTimeout(() => {
      if (!stats.barrierOpened) stats.timedOut = true;
      finish(false);
    }, barrierTimeoutMs);
    barrierWaiters.add(finish);
  });
}

async function streamTurn(request, response, body) {
  const text = newestUserText(body);
  const marker = sessionMarker(text);
  stats.started += 1;
  stats.active += 1;
  stats.peakActive = Math.max(stats.peakActive, stats.active);
  openBarrierIfReady();

  let closed = false;
  let activeReleased = false;
  let finishHold = null;
  const releaseActive = () => {
    if (activeReleased) return;
    activeReleased = true;
    stats.active = Math.max(0, stats.active - 1);
  };
  const abortStream = () => {
    if (closed || response.writableEnded) return;
    closed = true;
    stats.aborted += 1;
    releaseActive();
    finishHold?.();
  };
  // ServerResponse 'close' tracks the upstream socket being torn down by the gateway.
  // IncomingMessage 'close' alone can fire when the request body completed, not on abort.
  request.on("aborted", abortStream);
  response.on("close", abortStream);

  response.writeHead(200, {
    "content-type": "text/event-stream",
    "cache-control": "no-cache",
    connection: "keep-alive",
  });
  const send = (value) => response.write(`data: ${JSON.stringify(value)}\n\n`);
  send(chunk({ role: "assistant", content: "" }));
  send(chunk({ content: "start " }));

  const opened = await barrierPromise();
  if (opened && holdMs > 0 && !closed && !response.destroyed) {
    await new Promise((resolve) => {
      let settled = false;
      const finish = () => {
        if (settled) return;
        settled = true;
        finishHold = null;
        clearTimeout(timer);
        resolve();
      };
      const timer = setTimeout(finish, holdMs);
      finishHold = finish;
      if (closed || response.destroyed) finish();
    });
  }
  if (closed || response.destroyed) {
    releaseActive();
    return;
  }

  // A barrier timeout is still streamed to a clean finish so the client reports an honest
  // correctness result; the provider stats expose the missing overlap separately. The
  // emission timestamp lets the driver measure the provider-emitted-frame delivery p99.
  send(chunk({
    content: `at=${Date.now()} session=${marker} overlap=${opened ? "barrier" : "timeout"}`,
  }));
  send(chunk({}, "stop"));
  response.write("data: [DONE]\n\n");
  response.end();
  releaseActive();
  stats.completions += 1;
}

function sendJson(response, status, value) {
  response.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" });
  response.end(JSON.stringify(value));
}

const server = createServer(async (request, response) => {
  const url = new URL(request.url ?? "/", "http://127.0.0.1");
  if (request.method === "GET" && /\/health\/?$/.test(url.pathname)) {
    sendJson(response, 200, { ok: true });
    return;
  }
  if (request.method === "GET" && /\/v1\/models\/?$/.test(url.pathname)) {
    sendJson(response, 200, { object: "list", data: [{ id: MODEL, object: "model" }] });
    return;
  }
  if (request.method === "GET" && /\/control\/stats\/?$/.test(url.pathname)) {
    sendJson(response, 200, { ...stats });
    return;
  }
  if (request.method === "POST" && /\/control\/reset\/?$/.test(url.pathname)) {
    if (stats.active !== 0) {
      sendJson(response, 409, { error: "cannot reset while provider streams are active" });
      return;
    }
    const body = await readBody(request);
    const stageTarget = body.target === undefined ? target : positiveInt(body.target, "target");
    resetStats(stageTarget);
    sendJson(response, 200, { ...stats });
    return;
  }
  if (request.method === "POST" && /\/v1\/chat\/completions\/?$/.test(url.pathname)) {
    const body = await readBody(request);
    if (requestLog) {
      appendFileSync(
        requestLog,
        `${JSON.stringify({
          at: new Date().toISOString(),
          authorization: request.headers.authorization ? "present" : "absent",
          user: newestUserText(body),
          stream: body.stream === true,
        })}\n`,
      );
    }
    if (body.stream !== true) {
      sendJson(response, 400, { error: "capacity provider only accepts streaming turns" });
      return;
    }
    await streamTurn(request, response, body);
    return;
  }
  sendJson(response, 404, { error: `unknown route ${request.method} ${url.pathname}` });
});

server.keepAliveTimeout = 0;
server.listen(0, "127.0.0.1", () => {
  const { port } = server.address();
  writeFileSync(addressFile, `http://127.0.0.1:${port}/v1\n`);
});

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    for (const release of [...barrierWaiters]) release(false);
    server.close(() => process.exit(0));
    setTimeout(() => process.exit(0), 1500).unref();
  });
}
