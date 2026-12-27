import { test } from "node:test";
import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer, request } from "node:http";
import { createConnection } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  createGatewaySwitchServer,
  ensureRustHistoryIndex,
  GATEWAY_SWITCH_ACTION_PATH,
  GATEWAY_SWITCH_PATH,
  GATEWAY_SWITCH_STATUS_PATH,
  readPersistedGatewayTarget,
  resolveInitialGatewayTarget,
  sealRustHistory,
  verifySwitchJwt,
  writePersistedGatewayTarget,
} from "./gateway-switch-supervisor.mjs";

function base64Url(input) {
  return Buffer.from(input)
    .toString("base64")
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replaceAll("=", "");
}

function signTestJwt(payload, secret) {
  const h = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const p = base64Url(JSON.stringify(payload));
  const sig = createHmac("sha256", Buffer.from(secret, "utf8"))
    .update(`${h}.${p}`)
    .digest("base64")
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replaceAll("=", "");
  return `${h}.${p}.${sig}`;
}

function send(port, options, body) {
  return new Promise((resolveReq, reject) => {
    const req = request({ hostname: "127.0.0.1", port, agent: false, ...options }, (res) => {
      const chunks = [];
      res.on("data", (chunk) => chunks.push(chunk));
      res.on("end", () =>
        resolveReq({
          status: res.statusCode,
          headers: res.headers,
          body: Buffer.concat(chunks).toString("utf8"),
        }),
      );
    });
    req.on("error", reject);
    if (body !== undefined) req.write(body);
    req.end();
  });
}

test("verifySwitchJwt enforces HS256 signature, expiry, and non-purpose claims", () => {
  const secret = "test-jwt-secret-value-123456";
  const now = 2_000_000_000;
  const valid = signTestJwt({ sub: "user-1", username: "jakob", exp: now + 3600 }, secret);
  assert.deepEqual(verifySwitchJwt(valid, secret, now), { id: "user-1", username: "jakob" });
  assert.equal(verifySwitchJwt(valid, "wrong-secret", now), null);
  assert.equal(verifySwitchJwt(valid, secret, now + 3600), null);
  const purposeToken = signTestJwt(
    { sub: "user-1", username: "jakob", purpose: "oauth", exp: now + 3600 },
    secret,
  );
  assert.equal(verifySwitchJwt(purposeToken, secret, now), null);
});

test("createGatewaySwitchServer supports on-the-fly API switching, CORS for native clients, recovery CSRF/key auth, SSE, and WebSockets", async (t) => {
  const jwtSecret = "super-secret-jwt-key-for-switch-tests";
  const recoveryKey = "b".repeat(64);
  const now = Math.floor(Date.now() / 1000);
  const jakobToken = signTestJwt({ sub: "user-jakob", username: "jakob", exp: now + 3600 }, jwtSecret);
  const unknownUserToken = signTestJwt({ sub: "deleted-user", username: "ghost", exp: now + 3600 }, jwtSecret);

  const changes = [];
  const controller = {
    active: "ts",
    switching: false,
    target: null,
    phase: "idle",
    phaseLabel: "",
    lastError: null,
    lastSwitchAt: null,
    status() {
      return {
        enabled: true,
        active: this.active,
        switching: this.switching,
        target: this.target,
        phase: this.phase,
        phaseLabel: this.phaseLabel,
        lastError: this.lastError,
        lastSwitchAt: this.lastSwitchAt,
        recoveryPath: GATEWAY_SWITCH_PATH,
        releases: this.releases,
      };
    },
    startSwitch(target) {
      changes.push(`async:${target}`);
      this.active = target;
      return Promise.resolve();
    },
    async switchTo(target) {
      changes.push(`sync:${target}`);
      this.active = target;
    },
  };

  const seenByBackend = [];
  const backend = createServer((req, res) => {
    seenByBackend.push({ url: req.url, host: req.headers.host });
    if (req.url === "/stream") {
      res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" });
      res.write("data: streamed-ok\n\n");
      res.end();
      return;
    }
    res.writeHead(200, {
      "content-type": "application/json",
      "set-cookie": ["a=1; Path=/", "b=2; HttpOnly"],
    });
    res.end(JSON.stringify({ active: controller.active, host: req.headers.host }));
  });
  backend.on("upgrade", (req, socket) => {
    socket.write(
      `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nX-Host: ${req.headers.host}\r\n\r\n`,
    );
    socket.on("data", (chunk) => socket.write(chunk));
    socket.on("end", () => socket.end());
  });
  backend.listen(0, "127.0.0.1");
  await once(backend, "listening");
  t.after(() => {
    backend.closeAllConnections();
    backend.close();
  });

  const front = createGatewaySwitchServer({
    controller,
    backendPort: backend.address().port,
    jwtSecret,
    recoveryKey,
    allowedOrigins: ["https://jait.basenetwork.net"],
    userExists: (id) => id === "user-jakob",
  });
  front.listen(0, "127.0.0.1");
  await once(front, "listening");
  const frontPort = front.address().port;
  t.after(() => {
    front.closeAllConnections();
    front.close();
  });

  // 1. Proxies regular HTTP, SSE, and WebSockets across any host (remote HTTPS, localhost, LAN).
  const proxied = await send(frontPort, {
    method: "GET",
    path: "/health",
    headers: { host: "jait.basenetwork.net" },
  });
  assert.equal(proxied.status, 200);
  assert.deepEqual(proxied.headers["set-cookie"], ["a=1; Path=/", "b=2; HttpOnly"]);
  assert.equal(JSON.parse(proxied.body).host, "jait.basenetwork.net");

  const sse = await send(frontPort, {
    method: "GET",
    path: "/stream",
    headers: { host: `127.0.0.1:${frontPort}` },
  });
  assert.equal(sse.status, 200);
  assert.match(sse.body, /data: streamed-ok/);

  const wsEcho = await new Promise((resolveWs, reject) => {
    const client = createConnection(frontPort, "127.0.0.1");
    let buf = "";
    client.on("connect", () => {
      client.write(
        "GET / HTTP/1.1\r\nHost: jait.basenetwork.net\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
      );
    });
    client.on("data", (chunk) => {
      buf += chunk.toString("utf8");
      if (buf.includes("\r\n\r\n") && !buf.includes("hello-ws")) {
        client.write("hello-ws");
      } else if (buf.includes("hello-ws")) {
        client.end();
        resolveWs(buf);
      }
    });
    client.on("error", reject);
  });
  assert.match(wsEcho, /101 Switching Protocols/);
  assert.match(wsEcho, /X-Host: jait\.basenetwork\.net/);

  // 2. Status route rejects unauthenticated & unknown DB users, accepts cookie & Bearer.
  assert.equal(
    (await send(frontPort, { method: "GET", path: GATEWAY_SWITCH_STATUS_PATH, headers: { host: "jait.basenetwork.net" } })).status,
    401,
  );
  assert.equal(
    (
      await send(frontPort, {
        method: "GET",
        path: GATEWAY_SWITCH_STATUS_PATH,
        headers: { host: "jait.basenetwork.net", authorization: `Bearer ${unknownUserToken}` },
      })
    ).status,
    401,
  );
  const statusOk = await send(frontPort, {
    method: "GET",
    path: GATEWAY_SWITCH_STATUS_PATH,
    headers: { host: "jait.basenetwork.net", cookie: `jait_token=${jakobToken}` },
  });
  assert.equal(statusOk.status, 200);
  assert.equal(JSON.parse(statusOk.body).active, "ts");

  controller.releases = { rustAvailable: false, rust: null };
  const unavailable = await send(frontPort, { method: "GET", path: GATEWAY_SWITCH_PATH, headers: { host: "jait.basenetwork.net" } });
  assert.match(unavailable.body, /Latest build unavailable/);
  assert.match(unavailable.body, /value="rust"[^>]*disabled/);
  assert.doesNotMatch(unavailable.body, /value="ts"[^>]*disabled/);
  delete controller.releases;

  // 3. On-the-fly JSON switch enforces X-Jait-Switch and Origin for cookie auth, works for Web and Capacitor/Tauri Bearer.
  const noHeader = await send(
    frontPort,
    {
      method: "POST",
      path: GATEWAY_SWITCH_ACTION_PATH,
      headers: {
        host: "jait.basenetwork.net",
        origin: "https://jait.basenetwork.net",
        cookie: `jait_token=${jakobToken}`,
        "content-type": "application/json",
      },
    },
    JSON.stringify({ target: "rust" }),
  );
  assert.equal(noHeader.status, 403);

  const evilOrigin = await send(
    frontPort,
    {
      method: "POST",
      path: GATEWAY_SWITCH_ACTION_PATH,
      headers: {
        host: "jait.basenetwork.net",
        origin: "https://evil.example",
        cookie: `jait_token=${jakobToken}`,
        "x-jait-switch": "1",
        "content-type": "application/json",
      },
    },
    JSON.stringify({ target: "rust" }),
  );
  assert.equal(evilOrigin.status, 403);

  const switchedToRust = await send(
    frontPort,
    {
      method: "POST",
      path: GATEWAY_SWITCH_ACTION_PATH,
      headers: {
        host: "jait.basenetwork.net",
        origin: "https://jait.basenetwork.net",
        cookie: `jait_token=${jakobToken}`,
        "x-jait-switch": "1",
        "content-type": "application/json",
      },
    },
    JSON.stringify({ target: "rust" }),
  );
  assert.equal(switchedToRust.status, 202);
  assert.equal(controller.active, "rust");

  // Native Capacitor/Tauri preflight + Bearer switch back to TS.
  const preflight = await send(frontPort, {
    method: "OPTIONS",
    path: GATEWAY_SWITCH_ACTION_PATH,
    headers: { host: "jait.basenetwork.net", origin: "capacitor://localhost" },
  });
  assert.equal(preflight.status, 204);
  assert.equal(preflight.headers["access-control-allow-origin"], "capacitor://localhost");

  const evilPreflight = await send(frontPort, {
    method: "OPTIONS",
    path: GATEWAY_SWITCH_ACTION_PATH,
    headers: { host: "jait.basenetwork.net", origin: "https://evil.example" },
  });
  assert.equal(evilPreflight.status, 403);

  const nativeSwitchToTs = await send(
    frontPort,
    {
      method: "POST",
      path: GATEWAY_SWITCH_ACTION_PATH,
      headers: {
        host: "jait.basenetwork.net",
        origin: "capacitor://localhost",
        authorization: `Bearer ${jakobToken}`,
        "x-jait-switch": "1",
        "content-type": "application/json",
      },
    },
    JSON.stringify({ target: "ts" }),
  );
  assert.equal(nativeSwitchToTs.status, 202);
  assert.equal(controller.active, "ts");

  // 4. Recovery page works when backend is down — both via signed-in CSRF one-click and via recovery key.
  controller.active = null;
  const downHtml = await send(frontPort, {
    method: "GET",
    path: "/",
    headers: { host: "jait.basenetwork.net", accept: "text/html" },
  });
  assert.equal(downHtml.status, 503);
  assert.match(downHtml.body, /href="\/_jait\/gateway"/);

  const downJson = await send(frontPort, {
    method: "GET",
    path: "/api/sessions",
    headers: { host: "jait.basenetwork.net", accept: "application/json" },
  });
  assert.equal(downJson.status, 503);
  assert.equal(JSON.parse(downJson.body).error, "GATEWAY_UNAVAILABLE");

  const recoverySignedIn = await send(frontPort, {
    method: "GET",
    path: GATEWAY_SWITCH_PATH,
    headers: { host: "jait.basenetwork.net", cookie: `jait_token=${jakobToken}` },
  });
  assert.equal(recoverySignedIn.status, 200);
  const csrfMatch = /name="csrf" value="([a-f0-9]{64})"/.exec(recoverySignedIn.body);
  assert.ok(csrfMatch, "Expected CSRF token on signed-in recovery page");

  const postWithCsrf = await send(
    frontPort,
    {
      method: "POST",
      path: GATEWAY_SWITCH_PATH,
      headers: {
        host: "jait.basenetwork.net",
        origin: "https://jait.basenetwork.net",
        cookie: `jait_token=${jakobToken}`,
        "content-type": "application/x-www-form-urlencoded",
      },
    },
    `csrf=${csrfMatch[1]}&target=rust`,
  );
  assert.equal(postWithCsrf.status, 303);
  assert.equal(postWithCsrf.headers.location, `${GATEWAY_SWITCH_PATH}?switched=rust`);
  assert.equal(controller.active, "rust");

  // Unauthenticated recovery key path also works.
  const postWithKey = await send(
    frontPort,
    {
      method: "POST",
      path: GATEWAY_SWITCH_PATH,
      headers: {
        host: "jait.basenetwork.net",
        origin: "https://jait.basenetwork.net",
        "content-type": "application/x-www-form-urlencoded",
      },
    },
    `key=${recoveryKey}&target=ts`,
  );
  assert.equal(postWithKey.status, 303);
  assert.equal(controller.active, "ts");

  // Wrong recovery key and missing CSRF are rejected.
  const badKey = await send(
    frontPort,
    {
      method: "POST",
      path: GATEWAY_SWITCH_PATH,
      headers: {
        host: "jait.basenetwork.net",
        origin: "https://jait.basenetwork.net",
        "content-type": "application/x-www-form-urlencoded",
      },
    },
    `key=${"0".repeat(64)}&target=rust`,
  );
  assert.equal(badKey.status, 403);
  assert.equal(seenByBackend.some((entry) => entry.url.startsWith("/_jait")), false);
  assert.deepEqual(changes, ["async:rust", "async:ts", "sync:rust", "sync:ts"]);

  // Localhost dev/desktop port is accepted for Bearer-authenticated native clients.
  const localPortPreflight = await send(frontPort, {
    method: "OPTIONS",
    path: GATEWAY_SWITCH_ACTION_PATH,
    headers: { host: "jait.basenetwork.net", origin: "http://localhost:1420" },
  });
  assert.equal(localPortPreflight.status, 204);
  assert.equal(localPortPreflight.headers["access-control-allow-origin"], "http://localhost:1420");
});

test("ensureRustHistoryIndex and sealRustHistory create partial index and seal Rust chat boundaries", async () => {
  const { execFileSync } = await import("node:child_process");
  const { fileURLToPath } = await import("node:url");
  const supervisorBin = fileURLToPath(new URL("./gateway-switch-supervisor.mjs", import.meta.url));
  const dir = mkdtempSync(join(tmpdir(), "jait-switch-seal-"));
  const dbPath = join(dir, "jait.db");
  try {
    const db = new DatabaseSync(dbPath);
    db.exec(`
      CREATE TABLE users(id TEXT PRIMARY KEY);
      CREATE TABLE sessions(id TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id));
      CREATE TABLE messages(id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id), role TEXT, content TEXT);
      CREATE TABLE session_events(session_id TEXT NOT NULL, log_id INTEGER NOT NULL, type TEXT NOT NULL, payload TEXT, created_at INTEGER, PRIMARY KEY(session_id, log_id));
      INSERT INTO users VALUES ('u1');
      INSERT INTO sessions VALUES ('s1', 'u1');
      INSERT INTO messages VALUES ('rust-chat:s1:1', 's1', 'user', 'hi');
      INSERT INTO session_events VALUES ('s1', 1, 'rust.chat.message', '{}', 1);
    `);
    db.close();

    // Exercise out-of-process CLI helpers used during live switching.
    execFileSync(process.execPath, [supervisorBin, "--ensure-rust-index", dbPath], { stdio: "pipe" });
    execFileSync(process.execPath, [supervisorBin, "--seal-rust-history", dbPath], { stdio: "pipe" });

    // Direct synchronous exports remain idempotent.
    ensureRustHistoryIndex(dbPath);
    sealRustHistory(dbPath);

    const check = new DatabaseSync(dbPath, { readOnly: true });
    try {
      const idx = check
        .prepare("SELECT name FROM sqlite_schema WHERE type='index' AND name='idx_session_events_rust_chat'")
        .get();
      assert.equal(idx?.name, "idx_session_events_rust_chat");
      const handoff = check.prepare("SELECT through_log, owner_id FROM rust_chat_handoff WHERE session_id='s1'").get();
      assert.deepEqual({ ...handoff }, { through_log: 1, owner_id: "u1" });
      const imp = check.prepare("SELECT count(*) AS n FROM rust_chat_imports WHERE session_id='s1'").get();
      assert.equal(imp.n, 1);
    } finally {
      check.close();
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("persisted gateway target survives restarts while explicit overrides take precedence", () => {
  const dir = mkdtempSync(join(tmpdir(), "jait-switch-state-"));
  try {
    assert.equal(readPersistedGatewayTarget(dir), null);
    assert.equal(resolveInitialGatewayTarget(dir, {}), "ts");
    assert.equal(resolveInitialGatewayTarget(dir, { JAIT_GATEWAY_SWITCH_INITIAL: "rust" }), "rust");

    writePersistedGatewayTarget(dir, "rust");
    assert.equal(readPersistedGatewayTarget(dir), "rust");
    // Persisted choice wins over default JAIT_GATEWAY_SWITCH_INITIAL=ts so restarting while on Rust stays on Rust.
    assert.equal(resolveInitialGatewayTarget(dir, { JAIT_GATEWAY_SWITCH_INITIAL: "ts" }), "rust");
    assert.equal(
      resolveInitialGatewayTarget(dir, { JAIT_GATEWAY_SWITCH_INITIAL: "ts", JAIT_GATEWAY_SWITCH_INITIAL_OVERRIDE: "ts" }),
      "ts",
    );

    writePersistedGatewayTarget(dir, "ts");
    assert.equal(readPersistedGatewayTarget(dir), "ts");
    assert.equal(resolveInitialGatewayTarget(dir, { JAIT_GATEWAY_SWITCH_INITIAL: "rust" }), "ts");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
