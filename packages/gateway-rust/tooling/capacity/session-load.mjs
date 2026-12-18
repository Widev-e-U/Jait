#!/usr/bin/env node
// Authenticated streaming load driver for matched TypeScript/Rust gateway capacity runs.
//
// The gateway and capacity-provider.mjs are separate processes. Point both implementations at
// the same provider protocol, pass the gateway PID for Linux /proc RSS/CPU sampling, and use the
// same command for each implementation. This script records measurements; it never decides that a
// profile passed if the overlap barrier, reply correctness, or cleanup threshold was missed.
//
// Example (launch gateway/provider separately):
//   node tooling/capacity/session-load.mjs --url http://127.0.0.1:18123 --token "$TOKEN" \
//     --gateway-pid "$GATEWAY_PID" --provider-url http://127.0.0.1:<provider-port> \
//     --provider-pid "$PROVIDER_PID" --stages 25,100,250,500 --run-id rust-...
//
// --soak-minutes N performs repeated 500-turn rounds after the ramp for that many wall-clock minutes.
// --out writes the complete JSON record under .jait/artifacts/gateway-rust/session-capacity/ by
// default. The gateway's own RSS is sampled from /proc/<gateway-pid>/status; provider memory is
// reported separately so a fake provider is never counted inside gateway RSS.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

const args = parseArgs(process.argv.slice(2));
const gatewayUrl = trimSlash(required(args.url, "--url"));
const providerUrl = trimSlash(required(args["provider-url"], "--provider-url"));
const token = required(args.token, "--token");
const gatewayPid = positiveInt(required(args["gateway-pid"], "--gateway-pid"), "--gateway-pid");
const providerPid = args["provider-pid"] === undefined
  ? null
  : positiveInt(args["provider-pid"], "--provider-pid");
const stages = (args.stages || "25,100,250,500")
  .split(",")
  .map((part) => positiveInt(part.trim(), "--stages"));
const soakMinutes = args["soak-minutes"] === undefined
  ? 0
  : nonNegativeNumber(args["soak-minutes"], "--soak-minutes");
const warmupMs = args["warmup-ms"] === undefined
  ? 0
  : nonNegativeNumber(args["warmup-ms"], "--warmup-ms");
const sampleMs = args["sample-ms"] === undefined
  ? 0
  : nonNegativeNumber(args["sample-ms"], "--sample-ms");
const soakCancelCount = args["soak-cancel-count"] === undefined
  ? 0
  : nonNegativeNumber(args["soak-cancel-count"], "--soak-cancel-count");
const stageTimeoutMs = args["stage-timeout-ms"] === undefined
  ? 120_000
  : positiveInt(args["stage-timeout-ms"], "--stage-timeout-ms");
const soakStageTimeoutMs = args["soak-timeout-ms"] === undefined
  ? 120_000
  : positiveInt(args["soak-timeout-ms"], "--soak-timeout-ms");
const runId = args["run-id"] || `capacity-${new Date().toISOString().replace(/[:.]/g, "-")}`;
const out = resolve(
  args.out ||
    `.jait/artifacts/gateway-rust/session-capacity/${runId}.json`,
);

// Documented gateway-rust capacity thresholds. These are gates, never tunable defaults.
const REQUIRED_RAMP_STAGES = [25, 100, 250, 500];
const MIN_STAGE_WARMUP_MS = 120_000;
const MIN_STAGE_SAMPLE_MS = 600_000;
const MIN_SOAK_MINUTES = 60;
const CONTROL_P95_LIMIT_MS = 100;
const CONTROL_P99_LIMIT_MS = 250;
const DELIVERY_P99_LIMIT_MS = 250;
const CANCEL_ACK_P99_LIMIT_MS = 250;
const EFFECT_RELEASE_LIMIT_MS = 2_000;
const RSS_GROWTH_LIMIT_KB = 1024 * 1024;

function parseArgs(argv) {
  const parsed = {};
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    if (!flag.startsWith("--")) throw new Error(`unexpected argument: ${flag}`);
    const key = flag.slice(2);
    const value = argv[index + 1];
    if (value === undefined || value.startsWith("--")) throw new Error(`missing value for ${flag}`);
    parsed[key] = value;
    index += 1;
  }
  return parsed;
}
function required(value, name) {
  if (value === undefined || String(value).trim() === "") throw new Error(`${name} is required`);
  return String(value);
}
function trimSlash(value) {
  return value.replace(/\/+$/, "");
}
function positiveInt(raw, name) {
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 1) throw new Error(`${name} must be a positive integer`);
  return value;
}
function nonNegativeNumber(raw, name) {
  const value = Number(raw);
  if (!Number.isFinite(value) || value < 0) throw new Error(`${name} must be non-negative`);
  return value;
}
function sleep(ms) {
  return new Promise((resolvePromise) => setTimeout(resolvePromise, ms));
}
function percentile(values, fraction) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(fraction * sorted.length))];
}

function procSample(pid) {
  if (!Number.isSafeInteger(pid)) return null;
  try {
    const status = readFileSync(`/proc/${pid}/status`, "utf8");
    const fields = {};
    for (const line of status.split("\n")) {
      const match = /^([A-Za-z_]+):\s+(.+)$/.exec(line);
      if (match) fields[match[1]] = match[2].trim();
    }
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    const close = stat.lastIndexOf(")");
    const after = stat.slice(close + 2).split(" ");
    // fields after comm: state(3), ..., utime(14), stime(15), num_threads(20), ...
    const ticks = process.env.CLK_TCK ? Number(process.env.CLK_TCK) : 100;
    const cpuSeconds = (Number(after[11]) + Number(after[12])) / ticks;
    const kb = (field) => {
      const raw = fields[field];
      if (!raw) return null;
      const value = Number(raw.split(/\s+/)[0]);
      return Number.isFinite(value) ? value : null;
    };
    return {
      ts: Date.now(),
      rss_kb: kb("VmRSS"),
      rss_peak_kb: kb("VmHWM"),
      rss_anon_kb: kb("RssAnon"),
      rss_file_kb: kb("RssFile"),
      threads: Number(fields.Threads ?? 0) || null,
      fds: countFds(pid),
      cpu_seconds: Number.isFinite(cpuSeconds) ? Number(cpuSeconds.toFixed(3)) : null,
    };
  } catch {
    return null;
  }
}
function countFds(pid) {
  try {
    return readdirCount(`/proc/${pid}/fd`);
  } catch {
    return null;
  }
}
let directoryReader = null;
async function initDirectoryReader() {
  directoryReader = (await import("node:fs")).readdirSync;
}
function readdirCount(path) {
  if (!directoryReader) throw new Error("directory reader not ready");
  return directoryReader(path).length;
}

async function fetchJson(url, options = {}) {
  const response = await fetch(url, {
    ...options,
    signal: AbortSignal.timeout(options.timeoutMs ?? 10_000),
  });
  const text = await response.text();
  if (!response.ok) throw new Error(`${options.method ?? "GET"} ${url} -> ${response.status}: ${text.slice(0, 300)}`);
  return text ? JSON.parse(text) : {};
}

function authHeaders() {
  return { authorization: `Bearer ${token}` };
}

async function providerStats() {
  return fetchJson(`${providerUrl}/control/stats`);
}
async function resetProvider(stageTarget) {
  return fetchJson(`${providerUrl}/control/reset`, {
    method: "POST",
    headers: { ...authHeaders(), "content-type": "application/json" },
    body: JSON.stringify({ target: stageTarget }),
  });
}

async function waitReady(targetUrl, label) {
  const deadline = Date.now() + 30_000;
  let lastError = null;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`${targetUrl}/health`, {
        signal: AbortSignal.timeout(Math.min(2000, deadline - Date.now())),
      });
      if (response.ok) return;
      lastError = new Error(`status ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await sleep(200);
  }
  throw new Error(`${label} not ready at ${targetUrl}: ${lastError?.message || "timeout"}`);
}

function parseSseText(raw) {
  let text = "";
  let done = false;
  let cancelled = false;
  let sawError = false;
  for (const line of raw.split("\n")) {
    if (!line.startsWith("data: ")) continue;
    const payload = line.slice(6).trim();
    if (payload === "[DONE]") {
      done = true;
      continue;
    }
    try {
      const parsed = JSON.parse(payload);
      if (parsed?.type === "token" && typeof parsed.content === "string") {
        text += parsed.content;
      } else if (parsed?.type === "done") {
        done = true;
        if (parsed.cancelled === true) cancelled = true;
      } else if (parsed?.type === "error") {
        sawError = true;
      }
      const delta = parsed?.choices?.[0]?.delta?.content;
      if (typeof delta === "string") text += delta;
    } catch {
      // The driver reports malformed chunks through the final content mismatch or `done` flag.
    }
  }
  return { text, done, cancelled, sawError };
}

async function runTurn(sessionId, payload, timeoutMs) {
  const started = performance.now();
  let firstByteMs = null;
  let bytes = 0;
  try {
    const response = await fetch(`${gatewayUrl}/api/chat`, {
      method: "POST",
      headers: {
        ...authHeaders(),
        "content-type": "application/json",
        accept: "text/event-stream",
      },
      body: JSON.stringify({
        sessionId,
        content: `capacity turn [capacity-session:${sessionId}] ${payload}`,
      }),
      signal: AbortSignal.timeout(timeoutMs),
    });
    if (!response.ok) {
      const errorBody = await response.text();
      return {
        ok: false,
        status: response.status,
        error: errorBody.slice(0, 300),
        total_ms: performance.now() - started,
      };
    }
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let raw = "";
    let deliveryMs = null;
    let scanTail = "";
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (firstByteMs === null) firstByteMs = performance.now() - started;
      bytes += value.byteLength;
      const receivedAt = Date.now();
      const piece = decoder.decode(value, { stream: true });
      raw += piece;
      if (deliveryMs === null) {
        const scan = scanTail + piece;
        const emitted = /\bat=(\d{10,})\b/.exec(scan);
        if (emitted) deliveryMs = Math.max(0, receivedAt - Number(emitted[1]));
        scanTail = scan.slice(-64);
      }
    }
    raw += decoder.decode();
    const { text, done, cancelled, sawError } = parseSseText(raw);
    const expected = `session=${sessionId}`;
    const totalMs = performance.now() - started;
    return {
      ok: done && text.includes(expected) && !text.includes("timeout") && !cancelled,
      status: response.status,
      done,
      cancelled,
      saw_error: sawError,
      text,
      expected,
      bytes,
      first_byte_ms: firstByteMs,
      delivery_ms: deliveryMs,
      total_ms: totalMs,
    };
  } catch (error) {
    return {
      ok: false,
      error: String(error?.message || error),
      total_ms: performance.now() - started,
    };
  }
}

async function cancelTurn(sessionId) {
  const started = performance.now();
  try {
    const response = await fetch(`${gatewayUrl}/api/sessions/${encodeURIComponent(sessionId)}/cancel`, {
      method: "POST",
      headers: {
        ...authHeaders(),
        "content-type": "application/json",
        accept: "application/json",
      },
      body: JSON.stringify({}),
      signal: AbortSignal.timeout(10_000),
    });
    const raw = await response.text();
    let body = null;
    try { body = raw ? JSON.parse(raw) : null; } catch {}
    return {
      ok: response.ok && body?.cancelled === true,
      status: response.status,
      cancelled: body?.cancelled === true,
      ms: performance.now() - started,
      error: response.ok && body?.cancelled === true ? null : raw.slice(0, 300),
    };
  } catch (error) {
    return {
      ok: false,
      status: null,
      cancelled: false,
      ms: performance.now() - started,
      error: String(error?.message || error),
    };
  }
}

async function controlProbe() {
  const started = performance.now();
  try {
    const response = await fetch(`${gatewayUrl}/api/auth/me`, {
      headers: authHeaders(),
      signal: AbortSignal.timeout(5000),
    });
    const body = await response.text();
    let shapeOk = false;
    try {
      const parsed = JSON.parse(body);
      shapeOk =
        typeof parsed?.id === "string" &&
        parsed.id.length > 0 &&
        typeof parsed?.username === "string" &&
        parsed.username.length > 0;
    } catch {
      shapeOk = false;
    }
    return {
      ok: response.ok && shapeOk,
      status: response.status,
      shape_ok: shapeOk,
      endpoint: "/api/auth/me",
      ms: performance.now() - started,
    };
  } catch (error) {
    return { ok: false, status: null, shape_ok: false, endpoint: "/api/auth/me", ms: performance.now() - started, error: String(error?.message || error) };
  }
}

async function createSession(name) {
  const response = await fetch(`${gatewayUrl}/api/sessions`, {
    method: "POST",
    headers: {
      ...authHeaders(),
      "content-type": "application/json",
    },
    body: JSON.stringify({ name }),
    signal: AbortSignal.timeout(15_000),
  });
  const body = await response.text();
  if (!response.ok) {
    throw new Error(`session create failed: HTTP ${response.status} ${body.slice(0, 300)}`);
  }
  const parsed = JSON.parse(body);
  if (typeof parsed?.id !== "string" || !parsed.id) {
    throw new Error(`session create returned no id: ${body.slice(0, 300)}`);
  }
  return parsed.id;
}

const sessionCache = new Map();

async function measureStage(count, timeoutMs, round, options = {}) {
  const stageWarmupMs = options.warmupMs ?? 0;
  const stageSampleMs = options.sampleMs ?? 0;
  const stageCancelCount = options.cancelCount ?? 0;
  if (!Number.isSafeInteger(stageCancelCount) || stageCancelCount < 0 || stageCancelCount > count) {
    throw new Error(`stage cancellation count must be between 0 and ${count}`);
  }
  const beforeProvider = await providerStats();
  if (beforeProvider.active !== 0) {
    throw new Error(`provider still has ${beforeProvider.active} active streams before stage`);
  }
  const reset = await resetProvider(count);
  if (reset.target !== count) {
    throw new Error(`provider reset target is ${reset.target}, expected ${count}`);
  }
  const baselineGateway = procSample(gatewayPid);
  const baselineProvider = providerPid ? procSample(providerPid) : null;
  const baselineExtras = new Map(
    (args["extra-pid"] ? args["extra-pid"].split(",").map((raw) => positiveInt(raw, "--extra-pid")) : [])
      .map((pid) => [pid, procSample(pid)]),
  );
  if (!baselineGateway) throw new Error(`cannot read /proc/${gatewayPid}/status`);
  if (baselineGateway.rss_kb === null) throw new Error("gateway VmRSS unavailable in /proc status");

  const samples = [];
  const controlSamples = [];
  let sampling = true;
  const sampler = (async () => {
    while (sampling) {
      const gatewaySample = procSample(gatewayPid);
      if (gatewaySample) samples.push({ role: "gateway", pid: gatewayPid, ...gatewaySample });
      if (providerPid) {
        const providerSample = procSample(providerPid);
        if (providerSample) samples.push({ role: "provider", pid: providerPid, ...providerSample });
      }
      for (const extra of args["extra-pid"] ? args["extra-pid"].split(",").map((p) => positiveInt(p, "--extra-pid")) : []) {
        const extraSample = procSample(extra);
        if (extraSample) samples.push({ role: "extra", pid: extra, ...extraSample });
      }
      await sleep(100);
    }
  })();
  const controls = (async () => {
    while (sampling) {
      const probe = await controlProbe();
      controlSamples.push(probe);
      await sleep(250);
    }
  })();

  const stageStarted = performance.now();
  let sessionIds = sessionCache.get(count);
  if (!sessionIds) {
    sessionIds = await Promise.all(
      Array.from({ length: count }, (_, index) =>
        createSession(`${runId}-r${round}-s${String(index).padStart(4, "0")}`),
      ),
    );
    sessionCache.set(count, sessionIds);
  }

  let providerPeakActive = 0;
  let providerStarted = 0;
  let providerCompletions = 0;
  let providerAborted = 0;
  let barrierOpened = true;
  let barrierTimedOut = false;
  let results = [];
  let warmupWaves = 0;
  let warmupFailed = 0;
  let warmupBarrierFailed = false;
  let cancellationSummary = null;

  const runWave = async (phase, wave, cancelCount = 0) => {
    const resetWave = await resetProvider(count);
    if (resetWave.target !== count) {
      throw new Error(`provider reset target is ${resetWave.target}, expected ${count}`);
    }
    const waveTurns = sessionIds.map((sessionId, index) => {
      if (typeof sessionId !== "string" || !sessionId) {
        throw new Error(`missing session id at stream ${index}`);
      }
      return runTurn(
        sessionId,
        `round=${round} phase=${phase} wave=${wave} stream=${index}`,
        timeoutMs,
      );
    });
    let stats = null;
    let cancelRequests = [];
    let cancelWaitSeen = false;
    let cancelWaitTimedOut = false;
    let abortedBeforeCancel = null;
    let cancelDispatchStarted = null;
    let effectReleaseMs = null;
    if (cancelCount > 0) {
      // Wait until every provider stream is active, then cancel the selected subset while
      // the provider is still holding the barrier-open streams. The remaining streams then
      // complete normally, exercising real gateway cancellation rather than client aborts.
      const cancelDeadline = Date.now() + Math.max(1_000, Math.min(timeoutMs, 10_000));
      while (Date.now() < cancelDeadline) {
        stats = await providerStats();
        if ((stats.active ?? 0) >= count) {
          cancelWaitSeen = true;
          break;
        }
        await sleep(10);
      }
      if (cancelWaitSeen) {
        abortedBeforeCancel = stats.aborted ?? 0;
        cancelDispatchStarted = performance.now();
        cancelRequests = await Promise.all(sessionIds.slice(0, cancelCount).map(cancelTurn));
        // Upstream provider effects must terminate and release their slot within two
        // seconds of dispatching cancellation. Poll while the remaining streams are held.
        const releaseDeadline = performance.now() + EFFECT_RELEASE_LIMIT_MS;
        while (performance.now() < releaseDeadline) {
          const releaseStats = await providerStats();
          if ((releaseStats.aborted ?? 0) - abortedBeforeCancel >= cancelCount
              && (releaseStats.active ?? 0) <= count - cancelCount) {
            effectReleaseMs = performance.now() - cancelDispatchStarted;
            break;
          }
          await sleep(10);
        }
      } else {
        cancelWaitTimedOut = true;
      }
    }
    const waveResults = await Promise.all(waveTurns);
    const classifiedResults = waveResults.map((result, index) => {
      if (index >= cancelCount) return { ...result, cancelled_expected: false };
      // The gateway's cancellation path emits a generic done frame and closes the
      // stream before the provider completion marker arrives. A late cancel that
      // completes normally still contains the marker and fails this assertion.
      return {
        ...result,
        cancelled_expected: true,
        ok: result.done === true
          && result.saw_error !== true
          && typeof result.expected === "string"
          && !result.text.includes(result.expected),
      };
    });
    const cancelAckLatencies = cancelRequests
      .map((request) => request.ms)
      .filter((ms) => Number.isFinite(ms));
    const cancelAckP99 = percentile(cancelAckLatencies, 0.99);
    const cancelAckOk = cancelWaitSeen
      && cancelRequests.length === cancelCount
      && cancelRequests.every((request) => request.ok)
      && cancelAckLatencies.length === cancelCount
      && Number.isFinite(cancelAckP99)
      && cancelAckP99 <= CANCEL_ACK_P99_LIMIT_MS;
    const effectReleaseOk = cancelWaitSeen
      && effectReleaseMs !== null
      && effectReleaseMs <= EFFECT_RELEASE_LIMIT_MS;
    const cancellation = cancelCount > 0 ? {
      requested: cancelCount,
      active_seen: cancelWaitSeen,
      wait_timed_out: cancelWaitTimedOut,
      requests_ok: cancelWaitSeen
        && cancelRequests.length === cancelCount
        && cancelRequests.every((request) => request.ok),
      cancelled_done: classifiedResults.filter((result) => result.cancelled_expected && result.ok).length,
      unexpected_cancelled: classifiedResults.filter((result) => !result.cancelled_expected && result.cancelled === true).length,
      response_errors: cancelRequests.filter((request) => !request.ok).slice(0, 5),
      ack_latency_ms: {
        samples: cancelAckLatencies.length,
        p50: percentile(cancelAckLatencies, 0.5),
        p95: percentile(cancelAckLatencies, 0.95),
        p99: cancelAckP99,
        limit_ms: CANCEL_ACK_P99_LIMIT_MS,
        ok: cancelAckOk,
      },
      effect_release_ms: effectReleaseMs,
      effect_release_limit_ms: EFFECT_RELEASE_LIMIT_MS,
      effect_release_ok: effectReleaseOk,
      ok: cancelWaitSeen
        && !cancelWaitTimedOut
        && cancelRequests.length === cancelCount
        && cancelRequests.every((request) => request.ok)
        && cancelAckOk
        && effectReleaseOk
        && classifiedResults.filter((result) => result.cancelled_expected && result.ok).length === cancelCount
        && classifiedResults.every((result) => result.cancelled_expected || result.cancelled !== true)
        && classifiedResults.every((result) => result.cancelled_expected ? result.ok : result.ok !== false),
    } : null;
    const barrierDeadline = Date.now() + timeoutMs;
    while (Date.now() < barrierDeadline) {
      stats = await providerStats();
      if (stats.active === 0) break;
      await sleep(100);
    }
    if (!stats) stats = await providerStats();
    const waveBarrierFailed = stats.barrierOpened !== true || stats.timedOut === true;
    if (phase === "sample") {
      providerPeakActive = Math.max(providerPeakActive, stats.peakActive ?? 0);
      providerStarted += stats.started ?? 0;
      providerCompletions += stats.completions ?? 0;
      providerAborted += stats.aborted ?? 0;
      if (stats.barrierOpened !== true) barrierOpened = false;
      if (stats.timedOut === true) barrierTimedOut = true;
    }
    return {
      results: classifiedResults,
      barrierFailed: waveBarrierFailed,
      cancelFailed: cancellation ? !cancellation.ok : false,
      cancellation,
      failed: classifiedResults.filter((result) => !result.ok).length,
    };
  };

  const warmupStarted = performance.now();
  while (
    stageWarmupMs > 0
    && (warmupWaves === 0 || performance.now() - warmupStarted < stageWarmupMs)
  ) {
    warmupWaves += 1;
    const wave = await runWave("warmup", warmupWaves);
    warmupFailed += wave.failed;
    if (wave.barrierFailed) warmupBarrierFailed = true;
    if (wave.failed > 0 || wave.barrierFailed) break;
  }

  const warmupActualMs = warmupWaves > 0
    ? Math.max(performance.now() - warmupStarted, 0)
    : 0;
  const sampleStarted = performance.now();
  let sampleWaves = 0;
  while (true) {
    sampleWaves += 1;
    const waveCancelCount = stageCancelCount > 0 && sampleWaves === 1 ? stageCancelCount : 0;
    const wave = await runWave("sample", sampleWaves, waveCancelCount);
    results = results.concat(wave.results);
    if (wave.cancellation) cancellationSummary = wave.cancellation;
    if (wave.failed > 0 || wave.barrierFailed || wave.cancelFailed) break;
    if (stageSampleMs <= 0) break;
    if (performance.now() - sampleStarted >= stageSampleMs) break;
  }
  const sampleActualMs = Math.max(performance.now() - sampleStarted, 0);
  const loadMs = Math.max(sampleActualMs, 0.001);
  // Give the 100ms sampler a last observation, then stop background probes.
  await sleep(150);
  sampling = false;
  await Promise.all([sampler, controls]);

  const failed = results.filter((result) => !result.ok);
  const totalLatencies = results.map((result) => result.total_ms).filter(Number.isFinite);
  const firstByteLatencies = results.map((result) => result.first_byte_ms).filter(Number.isFinite);
  const gatewaySamples = samples.filter((sample) => sample?.role === "gateway");
  const gatewayRss = gatewaySamples
    .filter((sample) => sample.rss_kb !== null)
    .map((sample) => sample.rss_kb);
  const peakGatewayRssKb = gatewayRss.length ? Math.max(...gatewayRss) : baselineGateway.rss_kb;
  const providerSamples = providerPid
    ? samples.filter((sample) => sample?.role === "provider" && sample.rss_kb !== null)
    : [];
  const extraSamples = samples.filter((sample) => sample?.role === "extra");
  const controlResponses = controlSamples.filter((probe) => probe && Number.isFinite(probe.ms));
  const controlLatencies = controlResponses.map((probe) => probe.ms);
  const controlFailures = controlSamples.filter((probe) => !probe?.ok).length;
  const deliveryLatencies = results
    .filter((result) => !result.cancelled_expected)
    .map((result) => result.delivery_ms)
    .filter((ms) => Number.isFinite(ms));
  const deliveryMissing = results.filter(
    (result) => !result.cancelled_expected && !Number.isFinite(result.delivery_ms),
  ).length;
  const controlP95 = percentile(controlLatencies, 0.95);
  const controlP99 = percentile(controlLatencies, 0.99);
  const deliveryP99 = percentile(deliveryLatencies, 0.99);
  const rssIncreaseKb = peakGatewayRssKb - baselineGateway.rss_kb;
  const controlOk = controlSamples.length > 0
    && controlFailures === 0
    && Number.isFinite(controlP95) && controlP95 <= CONTROL_P95_LIMIT_MS
    && Number.isFinite(controlP99) && controlP99 <= CONTROL_P99_LIMIT_MS;
  const deliveryOk = deliveryMissing === 0
    && deliveryLatencies.length > 0
    && Number.isFinite(deliveryP99) && deliveryP99 <= DELIVERY_P99_LIMIT_MS;
  const rssOk = count !== 500 || rssIncreaseKb <= RSS_GROWTH_LIMIT_KB;
  const finalGateway = procSample(gatewayPid);
  const endProvider = await providerStats();

  return {
    sessions: count,
    round,
    warmup: {
      target_ms: stageWarmupMs,
      actual_ms: Number(warmupActualMs.toFixed(1)),
      waves: warmupWaves,
      failed_turns: warmupFailed,
      barrier_failed: warmupBarrierFailed,
    },
    sample: {
      target_ms: stageSampleMs,
      waves: sampleWaves,
      actual_ms: Number(sampleActualMs.toFixed(1)),
    },
    measured_load_ms: Number(loadMs.toFixed(1)),
    barrier_opened: barrierOpened,
    barrier_timed_out: barrierTimedOut,
    provider_peak_active: providerPeakActive,
    provider_started: providerStarted,
    provider_completions: providerCompletions,
    provider_aborted: providerAborted,
    correctness: {
      expected: count * sampleWaves,
      completed: results.length - failed.length,
      failed: failed.length,
      cancelled_expected: results.filter((result) => result.cancelled_expected).length,
      cancelled_done: results.filter((result) => result.cancelled_expected && result.ok).length,
      first_failures: failed.slice(0, 5),
    },
    soak_cancellation: cancellationSummary,
    latency_ms: {
      throughput_turns_per_second: loadMs > 0 ? Number((results.length / (loadMs / 1000)).toFixed(2)) : null,
      first_byte_p50: percentile(firstByteLatencies, 0.5),
      first_byte_p95: percentile(firstByteLatencies, 0.95),
      first_byte_p99: percentile(firstByteLatencies, 0.99),
      total_p50: percentile(totalLatencies, 0.5),
      total_p95: percentile(totalLatencies, 0.95),
      total_p99: percentile(totalLatencies, 0.99),
    },
    control: {
      probes: controlSamples.length,
      failures: controlFailures,
      p50_ms: percentile(controlLatencies, 0.5),
      p95_ms: controlP95,
      p99_ms: controlP99,
      max_ms: controlLatencies.length ? Math.max(...controlLatencies) : null,
      limits_ms: { p95: CONTROL_P95_LIMIT_MS, p99: CONTROL_P99_LIMIT_MS },
      ok: controlOk,
    },
    delivery: {
      samples: deliveryLatencies.length,
      missing: deliveryMissing,
      p50_ms: percentile(deliveryLatencies, 0.5),
      p95_ms: percentile(deliveryLatencies, 0.95),
      p99_ms: deliveryP99,
      limit_ms: DELIVERY_P99_LIMIT_MS,
      ok: deliveryOk,
    },
    gates: {
      control_ok: controlOk,
      delivery_ok: deliveryOk,
      rss_ok: rssOk,
      rss_limit_kb: count === 500 ? RSS_GROWTH_LIMIT_KB : null,
    },
    memory: {
      gateway_rss_baseline_kb: baselineGateway.rss_kb,
      gateway_rss_peak_kb: peakGatewayRssKb,
      gateway_rss_increase_kb: rssIncreaseKb,
      gateway_rss_increase_mib: Number(((peakGatewayRssKb - baselineGateway.rss_kb) / 1024).toFixed(1)),
      gateway_rss_final_kb: finalGateway?.rss_kb ?? null,
      gateway_rss_peak_observed_kb: finalGateway?.rss_peak_kb ?? null,
      gateway_threads_peak:
        gatewaySamples.reduce((peak, sample) => Math.max(peak, sample.threads ?? 0), 0) || null,
      gateway_fds_peak:
        gatewaySamples.reduce((peak, sample) => Math.max(peak, sample.fds ?? 0), 0) || null,
      gateway_cpu_seconds_start: baselineGateway.cpu_seconds,
      gateway_cpu_seconds_end: finalGateway?.cpu_seconds ?? null,
      provider_rss_baseline_kb: baselineProvider?.rss_kb ?? null,
      provider_rss_peak_kb: providerSamples.length
        ? Math.max(...providerSamples.map((sample) => sample.rss_kb))
        : baselineProvider?.rss_kb ?? null,
      extra_pids: args["extra-pid"]
        ? args["extra-pid"].split(",").map((raw) => {
            const pid = positiveInt(raw, "--extra-pid");
            const values = extraSamples.filter((sample) => sample.pid === pid);
            return {
              pid,
              rss_baseline_kb: baselineExtras.get(pid)?.rss_kb ?? null,
              rss_peak_kb: values.reduce((peak, sample) => Math.max(peak, sample.rss_kb ?? 0), 0) || null,
            };
          })
        : [],
    },
    provider_final: endProvider,
  };
}

async function waitCleanup(pid, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const status = readFileSync(`/proc/${pid}/status`, "utf8");
      const state = /^State:\s+(\S)/m.exec(status)?.[1];
      if (!state || state === "Z" || state === "X") return true;
    } catch {
      return true;
    }
    await sleep(50);
  }
  return false;
}

let exitCode = 1;
try {
  await initDirectoryReader();
  await waitReady(gatewayUrl, "gateway");
  await waitReady(providerUrl.replace(/\/v1$/, ""), "provider");
  const gatewayBaseline = procSample(gatewayPid);
  if (!gatewayBaseline) throw new Error(`gateway pid ${gatewayPid} is not readable`);

  const startedAt = new Date().toISOString();
  const ramp = [];
  for (const count of stages) {
    const result = await measureStage(count, stageTimeoutMs, stages.indexOf(count) + 1, {
      warmupMs,
      sampleMs,
    });
    ramp.push(result);
    console.log(
      `stage ${count}: active=${result.provider_peak_active} completed=${result.correctness.completed}/${result.correctness.expected} ` +
        `waves=${result.sample.waves} rss+${result.memory.gateway_rss_increase_mib}MiB ` +
        `control_p99=${result.control.p99_ms?.toFixed?.(1)}ms`,
    );
  }

  const soak = [];
  const highestStage = Math.max(...stages);
  const preSoakGateway = procSample(gatewayPid);
  const soakStartedAt = performance.now();
  if (soakMinutes > 0) {
    const highest = highestStage;
    const soakDeadline = Date.now() + soakMinutes * 60_000;
    let round = 0;
    while (Date.now() < soakDeadline) {
      round += 1;
      const remainingMs = soakDeadline - Date.now();
      if (soakCancelCount > 0) {
        const cancelCount = Math.min(soakCancelCount, highest);
        const cancelResult = await measureStage(
          highest,
          Math.min(soakStageTimeoutMs, Math.max(10_000, remainingMs)),
          100 + round,
          { cancelCount },
        );
        cancelResult.soak_phase = "cancel";
        soak.push(cancelResult);
        console.log(
          `soak round ${round} cancel: active=${cancelResult.provider_peak_active} ` +
            `cancelled=${cancelResult.soak_cancellation?.cancelled_done ?? 0}/${cancelCount} ` +
            `completed=${cancelResult.correctness.completed}/${cancelResult.correctness.expected}`,
        );
        if (!cancelResult.barrier_opened || cancelResult.barrier_timed_out ||
            cancelResult.correctness.failed > 0 || !cancelResult.soak_cancellation?.ok) {
          break;
        }
        const reconnectRemainingMs = soakDeadline - Date.now();
        if (reconnectRemainingMs <= 0) break;
        round += 1;
        const reconnectResult = await measureStage(
          highest,
          Math.min(soakStageTimeoutMs, Math.max(10_000, reconnectRemainingMs)),
          100 + round,
        );
        reconnectResult.soak_phase = "reconnect";
        soak.push(reconnectResult);
        console.log(
          `soak round ${round} reconnect: active=${reconnectResult.provider_peak_active} ` +
            `completed=${reconnectResult.correctness.completed}/${highest}`,
        );
        if (!reconnectResult.barrier_opened || reconnectResult.barrier_timed_out ||
            reconnectResult.correctness.failed > 0) {
          break;
        }
      } else {
        const result = await measureStage(
          highest,
          Math.min(soakStageTimeoutMs, Math.max(10_000, remainingMs)),
          100 + round,
        );
        soak.push(result);
        console.log(
          `soak round ${round}: active=${result.provider_peak_active} ` +
            `completed=${result.correctness.completed}/${highest}`,
        );
        if (!result.barrier_opened || result.barrier_timed_out || result.correctness.failed > 0) {
          // Keep the first failure in the record, but do not burn a 60-minute soak after a hard miss.
          break;
        }
      }
    }
  }

  if (soakMinutes > 0) await sleep(250);
  const soakActualMs = soakMinutes > 0 ? Math.max(performance.now() - soakStartedAt, 0) : 0;
  const finishedAt = new Date().toISOString();
  const finalGateway = procSample(gatewayPid);
  const finalProvider = await providerStats();
  const soakRssLimitKb = 1024 * 1024;
  const soakRetention = soakMinutes > 0 ? {
    pre_soak: {
      rss_kb: preSoakGateway?.rss_kb ?? null,
      fds: preSoakGateway?.fds ?? null,
      threads: preSoakGateway?.threads ?? null,
    },
    post_soak_idle: {
      rss_kb: finalGateway?.rss_kb ?? null,
      fds: finalGateway?.fds ?? null,
      threads: finalGateway?.threads ?? null,
    },
    rss_delta_kb: preSoakGateway?.rss_kb != null && finalGateway?.rss_kb != null
      ? finalGateway.rss_kb - preSoakGateway.rss_kb
      : null,
    rss_limit_kb: soakRssLimitKb,
    provider_active: finalProvider.active ?? null,
    ok: preSoakGateway?.rss_kb != null
      && finalGateway?.rss_kb != null
      && (finalGateway.rss_kb - preSoakGateway.rss_kb) <= soakRssLimitKb
      && (finalProvider.active ?? 0) === 0,
  } : null;
  const record = {
    schema: "jait-gateway-session-capacity-v1",
    run_id: runId,
    planned: {
      stages,
      warmup_ms: warmupMs,
      sample_ms: sampleMs,
      soak_minutes: soakMinutes,
      soak_actual_ms: Number(soakActualMs.toFixed(1)),
      soak_rounds: soak.length,
      soak_cancel_count: soakCancelCount,
      provider_target_uses_each_stage: true,
      required_ramp_stages: REQUIRED_RAMP_STAGES,
      thresholds: {
        control_p95_ms: CONTROL_P95_LIMIT_MS,
        control_p99_ms: CONTROL_P99_LIMIT_MS,
        delivery_p99_ms: DELIVERY_P99_LIMIT_MS,
        cancel_ack_p99_ms: CANCEL_ACK_P99_LIMIT_MS,
        effect_release_ms: EFFECT_RELEASE_LIMIT_MS,
        rss_growth_kb_at_500: RSS_GROWTH_LIMIT_KB,
        min_stage_warmup_ms: MIN_STAGE_WARMUP_MS,
        min_stage_sample_ms: MIN_STAGE_SAMPLE_MS,
        min_soak_minutes: MIN_SOAK_MINUTES,
      },
    },
    target: {
      gateway_url: gatewayUrl,
      provider_url: providerUrl,
      gateway_pid: gatewayPid,
      provider_pid: providerPid,
    },
    started_at: startedAt,
    finished_at: finishedAt,
    healthy_start: true,
    ramp,
    soak,
    soak_retention: soakRetention,
    final: {
      gateway_rss_kb: finalGateway?.rss_kb ?? null,
      gateway_rss_increase_from_start_kb:
        finalGateway?.rss_kb != null ? finalGateway.rss_kb - gatewayBaseline.rss_kb : null,
      provider_stats: finalProvider,
    },
    qualification: null,
    notes: [
      "Measurements come from running gateway processes; provider memory is reported separately.",
      "A stage is successful only if barrier_opened is true, correctness.failed is zero, and cleanup is checked.",
      "Soak cancel phases cancel active turns through the gateway cancel endpoint, verify cancelled done frames, then reconnect the same bounded session set.",
      "Kernel RSS includes allocator retention and is not an application-level heap measurement.",
      "This driver exercises active HTTP provider streaming plus cancel/reconnect soak. It does not yet generate the documented mixed-state, slow-reader, connected-subscriber, multi-owner or steady-arrival workload matrix; a passing streaming profile is not full workload qualification.",
    ],
  };
  const profileIssues = [];
  const stageOrderOk = stages.every((stage, index) =>
    index === 0 || stage > stages[index - 1]
  );
  if (!stageOrderOk) profileIssues.push("stages must be strictly increasing");
  for (const required of REQUIRED_RAMP_STAGES) {
    if (!stages.includes(required)) profileIssues.push(`missing required ramp stage ${required}`);
  }
  if (warmupMs < MIN_STAGE_WARMUP_MS) {
    profileIssues.push(`warmup_ms ${warmupMs} is below required ${MIN_STAGE_WARMUP_MS}`);
  }
  if (sampleMs < MIN_STAGE_SAMPLE_MS) {
    profileIssues.push(`sample_ms ${sampleMs} is below required ${MIN_STAGE_SAMPLE_MS}`);
  }
  if (soakMinutes < MIN_SOAK_MINUTES) {
    profileIssues.push(`soak_minutes ${soakMinutes} is below required ${MIN_SOAK_MINUTES}`);
  }
  for (const stage of ramp) {
    if (stage.warmup.actual_ms < MIN_STAGE_WARMUP_MS) {
      profileIssues.push(`stage ${stage.sessions} warm-up ${stage.warmup.actual_ms}ms below ${MIN_STAGE_WARMUP_MS}ms`);
    }
    if (stage.sample.actual_ms < MIN_STAGE_SAMPLE_MS) {
      profileIssues.push(`stage ${stage.sessions} sample ${stage.sample.actual_ms}ms below ${MIN_STAGE_SAMPLE_MS}ms`);
    }
  }
  if (soakActualMs < MIN_SOAK_MINUTES * 60_000) {
    profileIssues.push(`soak duration ${soakActualMs.toFixed(0)}ms is below ${MIN_SOAK_MINUTES * 60_000}ms`);
  }
  if (soakCancelCount < 1) {
    profileIssues.push("soak must exercise at least one authenticated cancel/reconnect cycle");
  }
  const stagePass = [...ramp, ...soak].every(
    (stage) =>
      stage.barrier_opened
      && !stage.barrier_timed_out
      && stage.correctness.failed === 0
      && stage.warmup.failed_turns === 0
      && !stage.warmup.barrier_failed
      && stage.sample.actual_ms > 0
      && stage.gates?.control_ok === true
      && stage.gates?.delivery_ok === true
      && stage.gates?.rss_ok === true
      && (!stage.soak_cancellation || stage.soak_cancellation.ok),
  );
  const soakCancelOk = soakCancelCount > 0
    && soakMinutes > 0
    && soak.some((stage) => stage.soak_phase === "cancel")
    && soak.some((stage) => stage.soak_phase === "reconnect")
    && soak
      .filter((stage) => stage.soak_phase === "cancel")
      .every((stage) =>
        stage.soak_cancellation?.ok
        && stage.correctness.cancelled_done === Math.min(soakCancelCount, highestStage));
  const soakRetentionOk = soakMinutes > 0 && soakRetention?.ok === true;
  const measuredGatesPass = stagePass && soakCancelOk && soakRetentionOk;
  const qualification = {
    streaming_profile_ok: profileIssues.length === 0 && measuredGatesPass,
    measured_gates_ok: measuredGatesPass,
    profile_issues: profileIssues,
    workload_scope:
      "active HTTP provider streaming plus authenticated /api/auth/me control probes and authenticated cancel/reconnect soak only",
    full_workload_matrix_qualified: false,
    workload_gaps: [
      "mixed resident sessions across streaming, approval wait, queued work and idle states",
      "connected-subscriber fan-out with separate two-subscriber measurements",
      "one-owner and multiple-owner quota workloads",
      "slow readers, approvals and bounded-history/pending-tool-resource phases",
      "steady arrival/ramp scheduling beyond synchronized waves",
      "durable event commit and database admission-wait latency as separate signals",
      "overload fairness, restart/replay and recovery behavior",
    ],
  };
  record.qualification = qualification;
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, `${JSON.stringify(record, null, 2)}\n`);
  console.log(`wrote ${out}`);
  // Long-profile measurements may pass their measured gates while the broader documented
  // workload matrix remains incomplete. Exit 0 certifies only the measured streaming profile;
  // full qualification is reported explicitly as false in the record.
  exitCode = measuredGatesPass && profileIssues.length === 0 ? 0 : 1;
} catch (error) {
  console.error(`capacity run failed: ${error?.stack || error}`);
  // Preserve failure evidence if a prior result path was known.
  try {
    mkdirSync(dirname(out), { recursive: true });
    writeFileSync(
      out,
      `${JSON.stringify({ schema: "jait-gateway-session-capacity-v1", run_id: runId, error: String(error?.message || error) }, null, 2)}\n`,
    );
  } catch {}
  exitCode = 1;
} finally {
  // The driver never owns the gateway or provider processes; cleanup is a separate measured step.
  if (args["final-health"] === "1") {
    const finalProbe = await controlProbe();
    console.log(`final health: ok=${finalProbe.ok} status=${finalProbe.status ?? "n/a"} ms=${finalProbe.ms.toFixed(1)}`);
    if (!finalProbe.ok) exitCode = 1;
  }
}
process.exit(exitCode);
