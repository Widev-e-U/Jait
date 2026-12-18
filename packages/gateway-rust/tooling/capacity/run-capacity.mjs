#!/usr/bin/env node
/**
 * External capacity run launcher. This tool does not modify gateway limits or
 * behavior; it only starts an isolated provider + gateway, runs session-load.mjs,
 * and records process teardown. It is measurement tooling, not a capacity gate:
 * see docs/gateway-rust-capacity.md for the profile a result must satisfy.
 *
 * Examples:
 *   node packages/gateway-rust/tooling/capacity/run-capacity.mjs --impl ts --stages 25
 *   node packages/gateway-rust/tooling/capacity/run-capacity.mjs --impl rust \
 *     --binary .jait/artifacts/gateway-rust-target/debug/jait-gateway --stages 25,100
 */
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import net from "node:net";
import { resolve } from "node:path";

const root = resolve(new URL("../../../..", import.meta.url).pathname);

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 2) {
    const key = argv[i];
    const value = argv[i + 1];
    if (!key?.startsWith("--") || value === undefined) {
      throw new Error(`invalid argument ${key ?? "(missing)"}`);
    }
    args[key.slice(2)] = value;
  }
  return args;
}

const args = parseArgs(process.argv.slice(2));
const impl = args.impl;
if (impl !== "ts" && impl !== "rust") {
  throw new Error("--impl must be ts or rust");
}
const runId = args["run-id"] || `${impl}-${new Date().toISOString().replace(/[:.]/g, "-")}`;
const stages = args.stages || "25,100,250,500";
const holdMs = Number(args["hold-ms"] || 1000);
const barrierTimeoutMs = Number(args["barrier-timeout-ms"] || 120_000);
const stageTimeoutMs = Number(args["stage-timeout-ms"] || 180_000);
const soakMinutes = Number(args["soak-minutes"] || 0);
const warmupMs = Number(args["warmup-ms"] || 0);
const sampleMs = Number(args["sample-ms"] || 0);
const maxStage = Math.max(...stages.split(",").map(Number));
const soakCancelCount = Number(
  args["soak-cancel-count"] ?? (soakMinutes > 0 ? Math.max(1, Math.floor(maxStage / 10)) : 0),
);
if (!Number.isFinite(holdMs) || holdMs <= 0 || !Number.isFinite(barrierTimeoutMs) || barrierTimeoutMs <= 0 ||
    !Number.isFinite(stageTimeoutMs) || stageTimeoutMs <= 0 || !Number.isFinite(soakMinutes) || soakMinutes < 0 ||
    !Number.isFinite(warmupMs) || warmupMs < 0 || !Number.isFinite(sampleMs) || sampleMs < 0 ||
    !Number.isSafeInteger(soakCancelCount) || soakCancelCount < 0 || soakCancelCount > maxStage) {
  throw new Error("hold, barrier-timeout, stage-timeout must be positive; soak-minutes/warmup-ms/sample-ms must be nonnegative; soak-cancel-count must be an integer between 0 and the highest stage");
}
if (soakCancelCount > 0 && soakMinutes <= 0) {
  throw new Error("soak-cancel-count requires soak-minutes > 0");
}

const capacityRoot = resolve(root, ".jait/artifacts/gateway-rust/session-capacity");
const out = args.out ? resolve(args.out) : resolve(capacityRoot, `${runId}.json`);
const runDir = resolve(capacityRoot, "runs", runId);
const homeDir = resolve(runDir, "home");
const stateDir = resolve(runDir, "state");
const logDir = resolve(runDir, "logs");
const providerAddressFile = resolve(runDir, "provider-address.txt");
const providerLog = resolve(runDir, "provider-requests.jsonl");
for (const dir of [capacityRoot, runDir, homeDir, stateDir, logDir]) mkdirSync(dir, { recursive: true });
for (const file of [providerAddressFile, providerLog]) rmSync(file, { force: true });

function freePort() {
  return new Promise((resolvePort, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close((error) => (error ? reject(error) : resolvePort(port)));
    });
  });
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

// Register the isolated run's owner through the gateway API so the token's
// subject resolves to a real row, exactly as for a native/CLI client.
async function registerUser(baseUrl, username, password) {
  const response = await fetch(`${baseUrl}/api/auth/register`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ username, password }),
    signal: AbortSignal.timeout(10_000),
  });
  const body = await response.text();
  if (!response.ok) {
    throw new Error(`registration failed: HTTP ${response.status} ${body}`);
  }
  const parsed = JSON.parse(body);
  if (typeof parsed.access_token !== "string" || !parsed.access_token) {
    throw new Error(`registration returned no access token: ${body}`);
  }
  return parsed.access_token;
}

function tailFile(path, max = 2000) {
  try {
    const text = readFileSync(path, "utf8");
    return text.slice(-max);
  } catch {
    return "";
  }
}

function fileMtime(path) {
  try {
    return statSync(path).mtime.toISOString();
  } catch {
    return null;
  }
}

function spawnLogged(command, commandArgs, options, logName) {
  const logPath = resolve(logDir, logName);
  const fd = openSync(logPath, "a");
  let child;
  try {
    child = spawn(command, commandArgs, {
      ...options,
      stdio: ["ignore", fd, fd],
    });
  } finally {
    closeSync(fd);
  }
  let exited = false;
  let exitInfo = null;
  const exitPromise = new Promise((resolveExit) => {
    child.once("exit", (code, signal) => {
      exited = true;
      exitInfo = { code, signal };
      resolveExit(exitInfo);
    });
  });
  return { child, logPath, exitPromise, isExited: () => exited, exitInfo: () => exitInfo };
}

async function waitForHealth(url, proc, timeoutMs = 30_000) {
  const deadline = Date.now() + timeoutMs;
  let lastError = "";
  while (Date.now() < deadline) {
    if (proc.isExited()) {
      throw new Error(`gateway exited before health check: ${JSON.stringify(proc.exitInfo())}; log: ${tailFile(proc.logPath)}`);
    }
    try {
      const response = await fetch(`${url}/health`, { signal: AbortSignal.timeout(2000) });
      if (response.ok) return response.status;
      lastError = `HTTP ${response.status}`;
    } catch (error) {
      lastError = String(error?.message ?? error);
    }
    await sleep(200);
  }
  throw new Error(`gateway did not become healthy: ${lastError}; log: ${tailFile(proc.logPath)}`);
}

async function waitForFile(path, timeoutMs = 10000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (existsSync(path)) return readFileSync(path, "utf8").trim();
    await sleep(25);
  }
  throw new Error(`timed out waiting for ${path}`);
}

async function stopProcess(proc, label, timeoutMs) {
  if (!proc) return { was_running: false, graceful: true, forced_kill: false, exit_ms: null, exit: null };
  if (proc.isExited()) {
    return { was_running: false, graceful: true, forced_kill: false, exit_ms: 0, exit: proc.exitInfo() };
  }
  const started = performance.now();
  proc.child.kill("SIGTERM");
  let forced = false;
  let timer;
  const timedOut = await Promise.race([
    proc.exitPromise.then(() => false),
    new Promise((resolveTimeout) => {
      timer = setTimeout(() => resolveTimeout(true), timeoutMs);
    }),
  ]);
  clearTimeout(timer);
  if (timedOut) {
    forced = true;
    proc.child.kill("SIGKILL");
    await proc.exitPromise;
  }
  return {
    label,
    was_running: true,
    graceful: !forced,
    forced_kill: forced,
    exit_ms: Math.round((performance.now() - started) * 10) / 10,
    exit: proc.exitInfo(),
  };
}

function portIsClosed(port) {
  return new Promise((resolveClosed) => {
    const socket = net.connect({ port, host: "127.0.0.1" });
    const finish = (closed) => {
      socket.destroy();
      resolveClosed(closed);
    };
    socket.once("connect", () => finish(false));
    socket.once("error", () => finish(true));
    socket.setTimeout(1000, () => finish(false));
  });
}

let provider = null;
let gateway = null;
let driver = null;
let startedAt = new Date().toISOString();
let token = "";
let secret = "";
let gatewayUrl = "";
let gatewayPort = 0;
let providerRoot = "";
let providerV1 = "";
let providerPort = 0;
let gatewayCommand = null;
let gatewayEntry = null;

try {
  const gatewayPortChosen = await freePort();
  gatewayPort = gatewayPortChosen;
  provider = spawnLogged(
    process.execPath,
    [resolve(root, "packages/gateway-rust/tooling/capacity/capacity-provider.mjs"), providerAddressFile, providerLog],
    {
      cwd: root,
      env: {
        ...process.env,
        HOME: homeDir,
        CAPACITY_TARGET: "1",
        CAPACITY_HOLD_MS: String(holdMs),
        CAPACITY_BARRIER_TIMEOUT_MS: String(barrierTimeoutMs),
        CAPACITY_MODEL: "capacity-model",
      },
    },
    "provider.log",
  );
  providerV1 = await waitForFile(providerAddressFile);
  if (!providerV1.startsWith("http://127.0.0.1:") || !providerV1.endsWith("/v1")) {
    throw new Error(`provider did not publish a loopback address: ${providerV1}`);
  }
  providerRoot = providerV1.replace(/\/v1$/, "");
  providerPort = Number(new URL(providerV1).port);
  if (!Number.isInteger(providerPort) || providerPort <= 0) {
    throw new Error(`provider published an invalid port: ${providerV1}`);
  }

  secret = randomBytes(32).toString("hex");
  gatewayUrl = `http://127.0.0.1:${gatewayPort}`;
  const baseEnv = {
    PATH: process.env.PATH ?? "",
    HOME: homeDir,
    TMPDIR: resolve(runDir, "tmp"),
    JAIT_STATE_DIR: stateDir,
    JAIT_DB_PATH: resolve(stateDir, "jait.db"),
    JWT_SECRET: secret,
  };
  mkdirSync(baseEnv.TMPDIR, { recursive: true });

  if (impl === "ts") {
    gatewayEntry = resolve(root, "packages/gateway/dist/index.js");
    if (!existsSync(gatewayEntry)) throw new Error(`missing ${gatewayEntry}; compile TypeScript gateway first`);
    gatewayCommand = {
      command: process.execPath,
      args: [gatewayEntry],
      env: {
        ...baseEnv,
        NODE_ENV: "test",
        LOG_LEVEL: "error",
        HOST: "127.0.0.1",
        PORT: String(gatewayPort),
        WS_PORT: String(await freePort()),
        LLM_PROVIDER: "openai",
        OPENAI_BASE_URL: providerV1,
        OPENAI_API_KEY: "capacity-local-key",
        OPENAI_MODEL: "capacity-model",
        OLLAMA_URL: providerRoot,
        OLLAMA_MODEL: "capacity-model",
      },
      cwd: resolve(root, "packages/gateway"),
    };
  } else {
    const binary = resolve(root, args.binary || ".jait/artifacts/gateway-rust-target/debug/jait-gateway");
    if (!existsSync(binary)) throw new Error(`missing Rust gateway binary ${binary}`);
    gatewayEntry = binary;
    gatewayCommand = {
      command: binary,
      args: [],
      env: {
        ...baseEnv,
        JAIT_RUST_APPLICATION: "1",
        JAIT_RUST_HOST: "127.0.0.1",
        JAIT_RUST_PORT: String(gatewayPort),
        JAIT_RUST_PROJECT_ROOT: root,
        JAIT_RUST_DB: resolve(stateDir, "capacity.db"),
        JAIT_RUST_CHAT: "1",
        JAIT_RUST_CHAT_BASE_URL: providerV1,
        JAIT_RUST_CHAT_API_KEY: "capacity-local-key",
        JAIT_RUST_CHAT_MODEL: "capacity-model",
      },
      cwd: root,
    };
  }

  if (!provider.isExited()) {
    // Free-port selection above is only for the gateway; keep provider's race window explicit.
  }
  gateway = spawnLogged(gatewayCommand.command, gatewayCommand.args, {
    cwd: gatewayCommand.cwd,
    env: gatewayCommand.env,
  }, "gateway.log");
  await waitForHealth(gatewayUrl, gateway);

  token = await registerUser(gatewayUrl, "capacity-user", "capacity-local-password");
  const driverOut = out;
  driver = spawnLogged(process.execPath, [
    resolve(root, "packages/gateway-rust/tooling/capacity/session-load.mjs"),
    "--url", gatewayUrl,
    "--token", token,
    "--gateway-pid", String(gateway.child.pid),
    "--provider-url", providerRoot,
    "--provider-pid", String(provider.child.pid),
    "--stages", stages,
    "--stage-timeout-ms", String(stageTimeoutMs),
    "--run-id", runId,
    "--out", driverOut,
    "--final-health", "1",
    ...(soakMinutes > 0 ? ["--soak-minutes", String(soakMinutes)] : []),
    ...(warmupMs > 0 ? ["--warmup-ms", String(warmupMs)] : []),
    ...(sampleMs > 0 ? ["--sample-ms", String(sampleMs)] : []),
    ...(soakCancelCount > 0 ? ["--soak-cancel-count", String(soakCancelCount)] : []),
  ], {
    cwd: root,
    env: { ...process.env, HOME: homeDir },
  }, "driver.log");

  const driverExit = await driver.exitPromise;
  const driverCode = driverExit.code;

  const gatewayStop = await stopProcess(gateway, "gateway", 15_000);
  const providerStop = await stopProcess(provider, "provider", 10_000);
  const gatewayPortClosed = await portIsClosed(gatewayPort);
  const providerPortClosed = await portIsClosed(providerPort);

  const teardownMeta = {
    gateway: { ...gatewayStop, port_closed_after: gatewayPortClosed },
    provider: { ...providerStop, port_closed_after: providerPortClosed },
  };
  const runnerMeta = {
    impl,
    launcher: "packages/gateway-rust/tooling/capacity/run-capacity.mjs",
    driver: "packages/gateway-rust/tooling/capacity/session-load.mjs",
    provider: "packages/gateway-rust/tooling/capacity/capacity-provider.mjs",
    started_at: startedAt,
    finished_at: new Date().toISOString(),
    run_id: runId,
    isolated_home: homeDir,
    logs: logDir,
    gateway_entry: gatewayEntry,
    gateway_entry_mtime: fileMtime(gatewayEntry),
    gateway_source_latest_mtime: impl === "ts"
      ? [
          "src/index.ts", "src/config.ts", "src/security/http-auth.ts",
        ].reduce((latest, rel) => {
          const mtime = fileMtime(resolve(root, "packages/gateway", rel));
          return mtime && (!latest || mtime > latest) ? mtime : latest;
        }, null)
      : [
          "src/main.rs", "src/lib.rs",
        ].reduce((latest, rel) => {
          const mtime = fileMtime(resolve(root, "packages/gateway-rust", rel));
          return mtime && (!latest || mtime > latest) ? mtime : latest;
        }, null),
    gateway_command: gatewayCommand.command,
    gateway_port: gatewayPort,
    provider_port: providerPort,
    stages,
    hold_ms: holdMs,
    barrier_timeout_ms: barrierTimeoutMs,
    stage_timeout_ms: stageTimeoutMs,
    soak_minutes: soakMinutes,
    soak_cancel_count: soakCancelCount,
    warmup_ms: warmupMs,
    sample_ms: sampleMs,
    driver_exit: driverExit,
    teardown: teardownMeta,
  };

  if (driverCode === 0 && existsSync(out)) {
    const record = JSON.parse(readFileSync(out, "utf8"));
    record.runner = runnerMeta;
    record.teardown = teardownMeta;
    writeFileSync(out, JSON.stringify(record, null, 2) + "\n");
  } else {
    const failurePath = resolve(capacityRoot, `${runId}.failure.json`);
    writeFileSync(failurePath, JSON.stringify({
      run_id: runId,
      status: "launcher_failure",
      driver_exit: driverExit,
      runner: runnerMeta,
      note: "No capacity record is claimed when the load driver did not exit successfully.",
    }, null, 2) + "\n");
    console.error(`Capacity driver failed (exit ${JSON.stringify(driverExit)}); see ${failurePath}`);
    console.error(tailFile(driver.logPath));
  }

  const teardownClean = gatewayStop.graceful && providerStop.graceful && gatewayPortClosed && providerPortClosed;
  const summary = {
    run_id: runId,
    impl,
    driver_exit: driverExit,
    out: existsSync(out) ? out : null,
    teardown_clean: teardownClean,
    gateway_stop_ms: gatewayStop.exit_ms,
    provider_stop_ms: providerStop.exit_ms,
  };
  console.log(JSON.stringify(summary));
  if (driverCode !== 0 || !teardownClean) process.exitCode = 1;
} catch (error) {
  console.error(String(error?.stack ?? error));
  try {
    const gatewayStop = await stopProcess(gateway, "gateway", 15_000);
    const providerStop = await stopProcess(provider, "provider", 10_000);
    console.error("cleanup after launcher error:", JSON.stringify({ gatewayStop, providerStop }));
  } catch (cleanupError) {
    console.error("cleanup failed:", String(cleanupError?.stack ?? cleanupError));
  }
  process.exitCode = 1;
}
