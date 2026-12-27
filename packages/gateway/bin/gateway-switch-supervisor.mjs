/**
 * Live TypeScript <-> Rust gateway switch supervisor.
 *
 * Keeps a lightweight HTTP/WebSocket front proxy on the configured gateway port
 * (default 0.0.0.0:8000) while owning exactly one loopback child gateway
 * (TypeScript or Rust) at a time on an internal loopback port.
 *
 * Every client (web, mobile web, desktop app, mobile app) hits the same gateway
 * address. `/_jait/gateway*` is served exclusively by this supervisor and never
 * reaches the child backend, so switching back to TypeScript remains reachable
 * even if Rust hangs, crashes, or serves a broken UI.
 */
import { execFile, spawn } from "node:child_process";
import { createHash, createHmac, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import { once } from "node:events";
import { createReadStream, existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, renameSync, statSync, writeFileSync } from "node:fs";
import { createServer, request } from "node:http";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { DatabaseSync, backup } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);
const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);

export const GATEWAY_SWITCH_PATH = "/_jait/gateway";
export const GATEWAY_SWITCH_STATUS_PATH = "/_jait/gateway/status";
export const GATEWAY_SWITCH_ACTION_PATH = "/_jait/gateway/switch";
const AUTH_COOKIE_NAME = "jait_token";
const DEFAULT_BACKUP_MAX_BYTES = 256 * 1024 * 1024; // 256 MiB
const DEFAULT_START_TIMEOUT_MS = 180_000; // 3 minutes (matches jait.mjs & safe-update.mjs)
const HOP_BY_HOP = [
  "connection",
  "keep-alive",
  "proxy-authenticate",
  "proxy-authorization",
  "te",
  "trailer",
  "transfer-encoding",
  "upgrade",
  "proxy-connection",
];
const NATIVE_WEBVIEW_ORIGINS = new Set([
  "tauri://localhost",
  "http://tauri.localhost",
  "https://tauri.localhost",
  "capacitor://localhost",
  "http://localhost",
  "https://localhost",
]);

function endToEndHeaders(headers) {
  const result = { ...headers };
  const extra = typeof headers.connection === "string" ? headers.connection.split(",") : [];
  for (const name of [...HOP_BY_HOP, ...extra]) {
    const key = name.trim().toLowerCase();
    if (key) delete result[key];
  }
  return result;
}

function escapeHtml(text) {
  return String(text ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function parseCookies(cookieHeader) {
  const out = Object.create(null);
  if (typeof cookieHeader !== "string" || !cookieHeader) return out;
  for (const part of cookieHeader.split(";")) {
    const idx = part.indexOf("=");
    if (idx <= 0) continue;
    const key = part.slice(0, idx).trim();
    const raw = part.slice(idx + 1).trim();
    if (!key) continue;
    try {
      out[key] = decodeURIComponent(raw);
    } catch {
      out[key] = raw;
    }
  }
  return out;
}

function extractBearer(headerValue) {
  if (typeof headerValue !== "string") return null;
  const trimmed = headerValue.trim();
  if (!trimmed.toLowerCase().startsWith("bearer ")) return null;
  const token = trimmed.slice(7).trim();
  return token || null;
}

function decodeBase64Url(segment) {
  if (!/^[A-Za-z0-9_-]+$/.test(segment)) return null;
  const pad = (4 - (segment.length % 4)) % 4;
  return Buffer.from(segment.replaceAll("-", "+").replaceAll("_", "/") + "=".repeat(pad), "base64");
}

/** Verify a Jait HS256 JWT without external dependencies (exact parity with TS & Rust). */
export function verifySwitchJwt(token, jwtSecret, nowSec = Math.floor(Date.now() / 1000)) {
  if (typeof token !== "string" || typeof jwtSecret !== "string" || !jwtSecret.trim()) return null;
  const parts = token.split(".");
  if (parts.length !== 3) return null;
  const [encodedHeader, encodedPayload, encodedSig] = parts;
  const headerBuf = decodeBase64Url(encodedHeader);
  const payloadBuf = decodeBase64Url(encodedPayload);
  const sigBuf = decodeBase64Url(encodedSig);
  if (!headerBuf || !payloadBuf || !sigBuf) return null;
  let header;
  let payload;
  try {
    header = JSON.parse(headerBuf.toString("utf8"));
    payload = JSON.parse(payloadBuf.toString("utf8"));
  } catch {
    return null;
  }
  if (!header || typeof header !== "object" || header.alg !== "HS256") return null;
  if (Array.isArray(header.crit) && header.crit.length > 0) return null;
  const expected = createHmac("sha256", Buffer.from(jwtSecret, "utf8"))
    .update(`${encodedHeader}.${encodedPayload}`)
    .digest();
  if (sigBuf.length !== expected.length || !timingSafeEqual(sigBuf, expected)) return null;
  if (!payload || typeof payload !== "object") return null;
  if (typeof payload.sub !== "string" || !payload.sub.trim()) return null;
  if (typeof payload.username !== "string" || !payload.username.trim()) return null;
  if (payload.purpose) return null;
  if (payload.exp !== undefined) {
    if (typeof payload.exp !== "number" || !Number.isFinite(payload.exp)) return null;
    if (nowSec >= Math.ceil(payload.exp)) return null;
  }
  if (payload.nbf !== undefined) {
    if (typeof payload.nbf !== "number" || !Number.isFinite(payload.nbf)) return null;
    if (nowSec < Math.floor(payload.nbf)) return null;
  }
  return { id: payload.sub, username: payload.username };
}

function csrfTokenFor(jwtSecret, userId, bucket) {
  return createHmac("sha256", Buffer.from(jwtSecret, "utf8"))
    .update(`jait-gateway-switch-csrf:${userId}:${bucket}`)
    .digest("hex");
}

function currentCsrfBucket(nowMs = Date.now()) {
  return Math.floor(nowMs / (10 * 60 * 1000));
}

function verifyCsrfToken(provided, jwtSecret, userId, nowMs = Date.now()) {
  if (typeof provided !== "string" || !/^[a-f0-9]{64}$/.test(provided)) return false;
  const providedBuf = Buffer.from(provided, "utf8");
  const bucket = currentCsrfBucket(nowMs);
  for (const candidateBucket of [bucket, bucket - 1]) {
    const expected = Buffer.from(csrfTokenFor(jwtSecret, userId, candidateBucket), "utf8");
    if (timingSafeEqual(providedBuf, expected)) return true;
  }
  return false;
}

/**
 * Partial index so checking/sealing durable `rust.chat.*` rows in a multi-GB
 * `session_events` table uses an index lookup instead of scanning millions of rows.
 */
export function ensureRustHistoryIndex(databasePath) {
  if (!existsSync(databasePath)) return;
  const db = new DatabaseSync(databasePath);
  try {
    db.exec("PRAGMA busy_timeout = 10000;");
    const hasTable = db
      .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='session_events'")
      .get();
    if (!hasTable) return;
    db.exec(
      "CREATE INDEX IF NOT EXISTS idx_session_events_rust_chat " +
        "ON session_events(session_id, log_id) WHERE type GLOB 'rust.chat.*';",
    );
  } finally {
    db.close();
  }
}

/**
 * Seal Rust's native chat transcript boundary on a stopped database so TypeScript
 * can continue writing to those chats and Rust can re-import later.
 */
export function sealRustHistory(databasePath) {
  if (!existsSync(databasePath)) return;
  const db = new DatabaseSync(databasePath);
  try {
    db.exec("PRAGMA busy_timeout = 10000; PRAGMA foreign_keys=ON;");
    const hasSessionEvents = db
      .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='session_events'")
      .get();
    if (!hasSessionEvents) return;
    db.exec(
      "CREATE INDEX IF NOT EXISTS idx_session_events_rust_chat " +
        "ON session_events(session_id, log_id) WHERE type GLOB 'rust.chat.*';",
    );
    db.exec(`BEGIN IMMEDIATE;
      CREATE TABLE IF NOT EXISTS rust_chat_imports(
        session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
        owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        PRIMARY KEY(session_id,message_id)
      );
      CREATE UNIQUE INDEX IF NOT EXISTS rust_chat_import_message ON rust_chat_imports(message_id);
      CREATE TABLE IF NOT EXISTS rust_chat_handoff(
        session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
        owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        through_log INTEGER NOT NULL);
      CREATE TEMP TABLE closed AS
        SELECT s.id AS session_id, s.user_id AS owner_id, max(e.log_id) AS through_log
        FROM sessions s JOIN session_events e ON e.session_id=s.id
        JOIN users u ON u.id=s.user_id
        WHERE e.type GLOB 'rust.chat.*' GROUP BY s.id;
      CREATE UNIQUE INDEX closed_session ON closed(session_id);`);
    const known = [
      "substr(m.id,1,length('rust-chat:'||c.session_id||':'))='rust-chat:'||c.session_id||':'",
      "EXISTS(SELECT 1 FROM rust_chat_imports i WHERE i.session_id=c.session_id AND i.owner_id=c.owner_id AND i.message_id=m.id)",
    ];
    for (const [table, column] of [
      ["rust_chat_client_ids", "client_id"],
      ["rust_chat_fork_messages", "message_id"],
      ["rust_chat_briefings", "message_id"],
    ]) {
      if (db.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?").get(table)) {
        known.push(`EXISTS(SELECT 1 FROM ${table} t WHERE t.session_id=c.session_id AND t.${column}=m.id)`);
      }
    }
    if (
      db
        .prepare(
          `SELECT 1 FROM closed c JOIN messages m ON m.session_id=c.session_id
           WHERE NOT (${known.join(" OR ")}) LIMIT 1`,
        )
        .get()
    ) {
      db.exec("ROLLBACK;");
      throw new Error("Unrecognized history at Rust shutdown");
    }
    db.exec(`INSERT INTO rust_chat_handoff SELECT * FROM closed WHERE true
        ON CONFLICT(session_id) DO UPDATE SET through_log=excluded.through_log
        WHERE owner_id=excluded.owner_id;
      INSERT INTO rust_chat_imports(session_id,owner_id,message_id)
        SELECT c.session_id,c.owner_id,m.id FROM closed c JOIN messages m ON m.session_id=c.session_id
        WHERE NOT EXISTS(SELECT 1 FROM rust_chat_imports i WHERE i.session_id=c.session_id
          AND i.owner_id=c.owner_id AND i.message_id=m.id);
      COMMIT;`);
  } finally {
    db.close();
  }
}

/**
 * Run SQLite maintenance (index creation or Rust history sealing) in a short-lived
 * helper process so scanning multi-GB tables never freezes the supervisor HTTP server.
 */
async function runDbMaintenanceAsync(flag, databasePath) {
  if (!existsSync(databasePath)) return;
  await execFileAsync(process.execPath, [__filename, flag, databasePath], {
    env: {
      PATH: process.env.PATH ?? "",
      HOME: process.env.HOME ?? homedir(),
    },
    timeout: 600_000,
    maxBuffer: 4 * 1024 * 1024,
  });
}

export function resolveWebDir(baseDir = __dirname) {
  const candidates = [
    process.env.JAIT_WEB_DIR?.trim(),
    resolve(baseDir, "../web-dist"),
    resolve(baseDir, "../../../apps/web/dist"),
  ].filter(Boolean);
  for (const dir of candidates) {
    if (existsSync(join(dir, "index.html"))) return realpathSync(dir);
  }
  return undefined;
}

export const GATEWAY_SWITCH_STATE_FILE = "gateway-switch-state.json";
export const STAGED_RUST_RELEASE_FILE = "staged-rust.json";
export const RUST_RELEASE_BINARY = "packages/gateway-rust/bin/jait-gateway";
const LOCAL_BUILD_ID = /^(?:rust-)?[a-f0-9]{16}-[0-9]{13}$/;
const RELEASE_VERSION = /^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?$/;

function releaseInfo(entry, version) {
  const buildId = entry && basename(resolve(dirname(entry), "../../.."));
  return {
    version: typeof version === "string" && RELEASE_VERSION.test(version) ? version : null,
    buildId: buildId && LOCAL_BUILD_ID.test(buildId) ? buildId : null,
  };
}

// Keep a small, append-only record of published build IDs, separate from the
// replaceable selection. Never search executable directories for alternatives.
export const RUST_PUBLICATIONS = ".rust-publications";
export function rustBuildTime(id) {
  if (typeof id !== "string" || !id.startsWith("rust-") || !LOCAL_BUILD_ID.test(id)) {
    throw new Error("Invalid Rust build ID");
  }
  return Number(id.split("-").at(-1));
}

export function latestPublishedRustId(root) {
  let latest = null;
  for (const id of readdirSync(join(root, RUST_PUBLICATIONS))) {
    const time = rustBuildTime(id);
    if (latest && time === rustBuildTime(latest)) throw new Error("Ambiguous Rust publication");
    if (!latest || time > rustBuildTime(latest)) latest = id;
  }
  return latest;
}

export function rustPublication(root, buildId) {
  const { version, sha256 } = JSON.parse(readFileSync(join(root, RUST_PUBLICATIONS, buildId), "utf8"));
  if (typeof version !== "string" || !RELEASE_VERSION.test(version) ||
      typeof sha256 !== "string" || !/^[0-9a-f]{64}$/.test(sha256)) {
    throw new Error("Invalid Rust publication");
  }
  return { version, sha256 };
}

export function readStagedRustRelease(root) {
  if (!root) return null;
  try {
    const manifest = join(root, STAGED_RUST_RELEASE_FILE);
    if (statSync(manifest).size > 1024) return null;
    const { buildId, version, sha256 } = JSON.parse(readFileSync(manifest, "utf8"));
    if (!buildId || buildId !== latestPublishedRustId(root)) return null;
    const published = rustPublication(root, buildId);
    if (published.version !== version || published.sha256 !== sha256) return null;
    const binary = join(realpathSync(root), buildId, RUST_RELEASE_BINARY);
    if (realpathSync(binary) !== binary) return null;
    const stat = statSync(binary);
    if (!stat.isFile() || !(stat.mode & 0o111)) return null;
    return { binary, info: { version, buildId }, sha256 };
  } catch {
    return null;
  }
}

export async function verifiedRustRelease(root) {
  const release = readStagedRustRelease(root);
  if (!release) throw new Error("Latest Rust build unavailable. Deploy Rust again.");
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(release.binary)) hash.update(chunk);
  if (hash.digest("hex") !== release.sha256) throw new Error("Latest Rust binary changed after verification");
  if (readStagedRustRelease(root)?.binary !== release.binary) throw new Error("Rust selection changed during verification");
  return release;
}

export function readPersistedGatewayTarget(stateDir) {
  if (!stateDir) return null;
  try {
    const raw = readFileSync(join(stateDir, GATEWAY_SWITCH_STATE_FILE), "utf8");
    const parsed = JSON.parse(raw);
    if (parsed && (parsed.active === "rust" || parsed.active === "ts")) {
      return parsed.active;
    }
  } catch {}
  return null;
}

export function writePersistedGatewayTarget(stateDir, active) {
  if (!stateDir || (active !== "rust" && active !== "ts")) return;
  try {
    mkdirSync(stateDir, { recursive: true, mode: 0o700 });
    const targetPath = join(stateDir, GATEWAY_SWITCH_STATE_FILE);
    const tmpPath = `${targetPath}.${process.pid}.${randomUUID().slice(0, 8)}.tmp`;
    writeFileSync(
      tmpPath,
      JSON.stringify({ active, updatedAt: new Date().toISOString() }, null, 2) + "\n",
      { mode: 0o600 },
    );
    renameSync(tmpPath, targetPath);
  } catch (err) {
    console.warn("[gateway-switch] Could not persist active gateway state:", err?.message ?? err);
  }
}

export function resolveInitialGatewayTarget(stateDir, env = process.env) {
  const override = env.JAIT_GATEWAY_SWITCH_INITIAL_OVERRIDE?.trim();
  if (override === "rust" || override === "ts") return override;
  const persisted = readPersistedGatewayTarget(stateDir);
  if (persisted) return persisted;
  return env.JAIT_GATEWAY_SWITCH_INITIAL === "rust" ? "rust" : "ts";
}

async function loadRustAcpAccountDefinitionsJson(baseDir = __dirname) {
  const existing = process.env.JAIT_ACP_ACCOUNT_DEFINITIONS?.trim();
  if (existing) return existing;
  try {
    const registryModPath = resolve(baseDir, "../dist/providers/acp-registry.js");
    if (!existsSync(registryModPath)) return undefined;
    const { loadAcpRegistryProviderConfigs } = await import(pathToFileURL(registryModPath).href);
    let fallbackDefinitions = [];
    const providerModPath = resolve(baseDir, "../dist/providers/acp-provider.js");
    if (existsSync(providerModPath)) {
      const { loadAcpProviderConfigs } = await import(pathToFileURL(providerModPath).href);
      if (typeof loadAcpProviderConfigs === "function") {
        fallbackDefinitions = loadAcpProviderConfigs();
      }
    }
    const configs = await loadAcpRegistryProviderConfigs({ fallbackDefinitions });
    if (!Array.isArray(configs) || configs.length === 0) return undefined;
    const sanitized = configs
      .filter((item) => item && typeof item.id === "string" && typeof item.command === "string")
      .map((item) => {
        const env = {};
        if (item.env && typeof item.env === "object") {
          for (const [k, v] of Object.entries(item.env)) {
            if (typeof v === "string" && k && !k.includes("=") && !k.includes("\0") && !v.includes("\0")) {
              env[k] = v;
            }
          }
        }
        let registry;
        if (item.registry && typeof item.registry === "object") {
          const reg = {};
          for (const key of ["id", "version", "distribution", "icon", "website", "repository"]) {
            if (typeof item.registry[key] === "string" && item.registry[key].trim()) {
              reg[key] = item.registry[key];
            }
          }
          if (Object.keys(reg).length > 0) registry = reg;
        }
        return {
          id: item.id,
          providerType: typeof item.providerType === "string" ? item.providerType : item.id,
          name: typeof item.name === "string" ? item.name : item.id,
          description: typeof item.description === "string" ? item.description : "",
          command: item.command,
          args: Array.isArray(item.args) ? item.args.filter((a) => typeof a === "string") : [],
          env,
          ...(typeof item.availabilityCommand === "string"
            ? { availabilityCommand: item.availabilityCommand }
            : {}),
          auth: item.auth !== false,
          ...(registry ? { registry } : {}),
        };
      });
    return JSON.stringify(sanitized);
  } catch (err) {
    console.warn("[gateway-switch] Could not preload ACP provider registry for Rust:", err?.message ?? err);
    return undefined;
  }
}

export class GatewaySwitchController {
  #child;
  #kind;
  #lastStartedKind = null;
  #busy = false;
  #shuttingDown = false;
  #target = null;
  #phase = "idle";
  #phaseLabel = "";
  #lastError = null;
  #lastSwitchAt = null;
  #switchPromise = null;
  #acpProvidersJson;
  #tsRestartTimer = null;
  #lastRustRelease = null;

  constructor({
    stateDir,
    databasePath,
    tsCommand = process.execPath,
    tsArgs,
    tsVersion,
    rustReleasesRoot,
    backendPort,
    baseEnv = process.env,
    jwtSecret,
    webDir,
    projectRoot,
    backupMaxBytes = DEFAULT_BACKUP_MAX_BYTES,
    startTimeoutMs,
    stdio = "inherit",
    autoRestartTsOnCrash = true,
    persistState = true,
    loadAcpProviders = () => loadRustAcpAccountDefinitionsJson(__dirname),
  }) {
    this.stateDir = stateDir;
    this.databasePath = databasePath;
    this.tsCommand = tsCommand;
    this.tsArgs = tsArgs;
    this.tsRelease = releaseInfo(tsArgs?.[0], tsVersion);
    this.rustReleasesRoot = rustReleasesRoot;
    this.backendPort = backendPort;
    this.baseEnv = { ...baseEnv };
    const envStartTimeout = Number(this.baseEnv.JAIT_GATEWAY_SWITCH_START_TIMEOUT_MS);
    this.startTimeoutMs =
      Number.isFinite(startTimeoutMs) && startTimeoutMs >= 5_000
        ? startTimeoutMs
        : Number.isFinite(envStartTimeout) && envStartTimeout >= 5_000
          ? envStartTimeout
          : DEFAULT_START_TIMEOUT_MS;
    // Never leak supervisor-only variables or recovery secrets into children or terminals.
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_RECOVERY_KEY;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_RUST_BIN;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_RUST_RELEASES;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_BACKEND_PORT;
    delete this.baseEnv.JAIT_RUST_PORT;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_PROJECT_ROOT;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_ORIGINS;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_INITIAL;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_INITIAL_OVERRIDE;
    delete this.baseEnv.JAIT_GATEWAY_SWITCH_START_TIMEOUT_MS;
    delete this.baseEnv.__JAIT_SWITCH_CHILD;
    this.jwtSecret = jwtSecret;
    this.webDir = webDir;
    this.projectRoot = projectRoot;
    this.backupMaxBytes = backupMaxBytes;
    this.stdio = stdio;
    this.autoRestartTsOnCrash = autoRestartTsOnCrash;
    this.persistState = persistState;
    this.loadAcpProviders = loadAcpProviders;
  }

  get active() {
    return this.#kind ?? null;
  }
  get switching() {
    return this.#busy;
  }
  get lastError() {
    return this.#lastError;
  }

  status() {
    const latest = readStagedRustRelease(this.rustReleasesRoot)?.info ?? null;
    const running = this.#kind === "rust" ? this.#lastRustRelease : null;
    return {
      enabled: true,
      active: this.#kind ?? null,
      switching: this.#busy,
      target: this.#target,
      phase: this.#phase,
      phaseLabel: this.#phaseLabel,
      lastError: this.#lastError,
      lastSwitchAt: this.#lastSwitchAt,
      recoveryPath: GATEWAY_SWITCH_PATH,
      releases: {
        ts: this.tsRelease,
        rust: running ?? latest,
        stagedRust: running?.buildId === latest?.buildId ? null : latest,
        rustAvailable: Boolean(latest),
      },
    };
  }

  #setPhase(phase, label) {
    this.#phase = phase;
    this.#phaseLabel = label;
  }

  #tsEnv() {
    const env = {
      ...this.baseEnv,
      __JAIT_SWITCH_CHILD: "1",
      JAIT_GATEWAY_RUNTIME: "ts",
      HOST: "127.0.0.1",
      PORT: String(this.backendPort),
      JAIT_STATE_DIR: this.stateDir,
      JAIT_DB_PATH: this.databasePath,
      JWT_SECRET: this.jwtSecret,
    };
    if (this.webDir) env.JAIT_WEB_DIR = this.webDir;
    return env;
  }

  async #rustEnv() {
    if (this.#acpProvidersJson === undefined && this.loadAcpProviders) {
      this.#acpProvidersJson = (await this.loadAcpProviders()) ?? null;
    }
    const env = {
      ...this.baseEnv,
      JAIT_RUST_APPLICATION: "1",
      JAIT_GATEWAY_RUNTIME: "rust",
      JAIT_STATE_DIR: this.stateDir,
      JAIT_RUST_DB: this.databasePath,
      JAIT_DB_PATH: this.databasePath,
      JAIT_RUST_PROJECT_ROOT: this.projectRoot,
      JWT_SECRET: this.jwtSecret,
      HOST: "127.0.0.1",
      JAIT_RUST_HOST: "127.0.0.1",
      PORT: String(this.backendPort),
      JAIT_RUST_PORT: String(this.backendPort),
    };
    if (this.webDir) env.JAIT_WEB_DIR = this.webDir;
    // Pass preloaded ACP registry entries as account-type definitions only (not
    // JAIT_ACP_PROVIDERS), so auth-required providers are never globally exposed
    // before the user connects an account.
    if (this.#acpProvidersJson && !env.JAIT_ACP_PROVIDERS?.trim()) {
      env.JAIT_ACP_ACCOUNT_DEFINITIONS = this.#acpProvidersJson;
    }
    return env;
  }

  async #stopChild() {
    if (this.#tsRestartTimer) {
      clearTimeout(this.#tsRestartTimer);
      this.#tsRestartTimer = null;
    }
    const child = this.#child;
    const wasRust = this.#kind === "rust" || (!child && this.#lastStartedKind === "rust");
    if (child) {
      this.#setPhase("stopping", wasRust ? "Stopping Rust gateway…" : "Stopping TypeScript gateway…");
      if (child.exitCode === null && child.signalCode === null) {
        const graceMs = this.#shuttingDown ? 6_000 : 20_000;
        try {
          const exited = once(child, "exit", { signal: AbortSignal.timeout(graceMs) });
          child.kill("SIGTERM");
          await exited;
        } catch {
          if (child.exitCode === null && child.signalCode === null) {
            const killed = once(child, "exit", { signal: AbortSignal.timeout(3_000) });
            child.kill("SIGKILL");
            await killed;
          }
        }
      }
      if (this.#child === child) {
        this.#child = undefined;
        this.#kind = undefined;
      }
    }
    if (wasRust) {
      this.#setPhase("preparing", "Sealing Rust chat history for TypeScript…");
      if (this.#shuttingDown) {
        sealRustHistory(this.databasePath);
      } else {
        await runDbMaintenanceAsync("--seal-rust-history", this.databasePath);
      }
      this.#lastStartedKind = null;
    }
  }

  async #prepareRust(rustBinary) {
    this.#setPhase("preparing", "Indexing chat history for Rust…");
    await runDbMaintenanceAsync("--ensure-rust-index", this.databasePath);
    const forceBackup = this.baseEnv.JAIT_GATEWAY_SWITCH_BACKUP === "1";
    const dbSize = existsSync(this.databasePath) ? statSync(this.databasePath).size : 0;
    if (existsSync(this.databasePath) && (forceBackup || dbSize <= this.backupMaxBytes)) {
      this.#setPhase("preparing", "Backing up database before Rust switch…");
      const copy = join(this.stateDir, `before-rust-${randomUUID()}.sqlite`);
      const db = new DatabaseSync(this.databasePath, { readOnly: true });
      try {
        await backup(db, copy);
      } finally {
        db.close();
      }
      const saved = new DatabaseSync(copy, { readOnly: true });
      try {
        if (saved.prepare("PRAGMA quick_check").get().quick_check !== "ok") {
          throw new Error("Pre-Rust database backup failed quick_check");
        }
      } finally {
        saved.close();
      }
    }
    this.#setPhase("preparing", "Importing TypeScript chat history for Rust…");
    const env = await this.#rustEnv();
    const { stdout } = await execFileAsync(rustBinary, ["--import-node-history"], {
      env,
      cwd: this.stateDir,
      encoding: "utf8",
      timeout: 600_000,
      maxBuffer: 16 * 1024 * 1024,
    });
    const report = JSON.parse(stdout.trim().split("\n").at(-1) || "{}");
    if (!report.applied || report.conflicts || report.unowned) {
      throw new Error(
        `Rust history import rejected (conflicts=${report.conflicts ?? "?"}, unowned=${report.unowned ?? "?"})`,
      );
    }
  }

  async #startChild(kind, rust) {
    this.#setPhase("starting", kind === "rust" ? "Starting Rust gateway…" : "Starting TypeScript gateway…");
    const env = kind === "rust" ? await this.#rustEnv() : this.#tsEnv();
    if (kind === "rust" && (await verifiedRustRelease(this.rustReleasesRoot)).binary !== rust.binary) {
      throw new Error("Rust selection changed during startup");
    }
    const child =
      kind === "rust"
        ? spawn(rust.binary, [], { cwd: this.stateDir, env, stdio: this.stdio })
        : spawn(this.tsCommand, this.tsArgs, { cwd: this.stateDir, env, stdio: this.stdio });
    this.#child = child;
    this.#lastStartedKind = kind;
    let spawnError = null;
    const onUnexpectedExit = (code, signal) => {
      if (this.#child !== child) return;
      const wasActive = this.#kind === kind;
      this.#child = undefined;
      this.#kind = undefined;
      if (!this.#busy && !this.#shuttingDown && wasActive) {
        const label = kind === "rust" ? "Rust" : "TypeScript";
        this.#lastError = `${label} gateway exited unexpectedly (${signal ?? `code ${code}`}).`;
        this.#setPhase("error", this.#lastError);
        console.error(`[gateway-switch] ${this.#lastError}`);
        if (kind === "ts" && this.autoRestartTsOnCrash) {
          this.#tsRestartTimer = setTimeout(() => {
            this.#tsRestartTimer = null;
            if (!this.#busy && !this.#shuttingDown && !this.#kind) {
              void this.switchTo("ts").catch((err) => {
                console.error("[gateway-switch] TypeScript auto-restart failed:", err?.message ?? err);
              });
            }
          }, 2000);
        }
      }
    };
    child.once("exit", onUnexpectedExit);
    child.once("error", (err) => {
      spawnError = err;
      if (!child.pid && this.#child === child) {
        this.#child = undefined;
        this.#kind = undefined;
      }
    });
    await once(child, "spawn");
    const deadline = Date.now() + this.startTimeoutMs;
    while (this.#child === child && Date.now() < deadline) {
      if (spawnError) throw spawnError;
      if (child.exitCode !== null || child.signalCode !== null) break;
      await delay(200);
      const response = await fetch(`http://127.0.0.1:${this.backendPort}/health`, {
        signal: AbortSignal.timeout(1500),
        redirect: "error",
      }).catch(() => null);
      if (response?.ok && this.#child === child) {
        const health = await response.json().catch(() => null);
        if (this.#child !== child) break;
        const release = kind === "rust" ? rust.info : this.tsRelease;
        const version = health?.version;
        const startedRelease = {
          ...release,
          version: typeof version === "string" && RELEASE_VERSION.test(version) ? version : release.version,
        };
        if (kind === "rust") this.#lastRustRelease = startedRelease;
        else this.tsRelease = startedRelease;
        this.#kind = kind;
        this.#lastSwitchAt = Date.now();
        if (this.persistState) writePersistedGatewayTarget(this.stateDir, kind);
        return;
      }
      await response?.body?.cancel();
    }
    throw new Error(`${kind === "rust" ? "Rust" : "TypeScript"} gateway failed to pass /health`);
  }

  /** Trigger a switch asynchronously and return the in-flight promise. */
  startSwitch(target) {
    if (!["rust", "ts", "off"].includes(target)) throw new Error("Unknown gateway target");
    if (this.#busy) throw new Error("Switch already in progress");
    if (target === this.#kind) return Promise.resolve();
    this.#switchPromise = this.switchTo(target).catch(() => {
      // Error is stored in #lastError for status callers.
    });
    return this.#switchPromise;
  }

  async switchTo(target) {
    if (!["rust", "ts", "off"].includes(target)) throw new Error("Unknown gateway target");
    if (this.#busy) throw new Error("Switch already in progress");
    if (target === this.#kind) return;
    if (target === "off") this.#shuttingDown = true;
    this.#busy = true;
    this.#target = target === "off" ? null : target;
    this.#lastError = null;
    try {
      // Reject an unavailable build without interrupting the working gateway.
      if (target === "rust" && this.#kind === "ts") {
        try { await verifiedRustRelease(this.rustReleasesRoot); }
        catch (error) {
          this.#lastError = error.message;
          throw error;
        }
      }
      await this.#stopChild();
      if (target === "off") {
        this.#setPhase("idle", "Stopped");
        return;
      }
      try {
        const rust = target === "rust" ? await verifiedRustRelease(this.rustReleasesRoot) : undefined;
        if (rust) await this.#prepareRust(rust.binary);
        await this.#startChild(target, rust);
        this.#setPhase("idle", "");
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.#lastError = message;
        console.error(`[gateway-switch] Switch to ${target} failed:`, message);
        try {
          await this.#stopChild();
        } catch (stopErr) {
          console.error("[gateway-switch] Cleanup stop failed:", stopErr);
        }
        if (target === "rust" && !this.#shuttingDown) {
          this.#setPhase("restarting-fallback", "Rust switch failed — restoring TypeScript gateway…");
          try {
            await this.#startChild("ts");
            this.#setPhase("idle", "");
          } catch (fallbackErr) {
            const fbMsg = fallbackErr instanceof Error ? fallbackErr.message : String(fallbackErr);
            this.#lastError = `${message} (TypeScript fallback also failed: ${fbMsg})`;
            this.#setPhase("error", this.#lastError);
          }
        } else {
          this.#setPhase("error", message);
        }
        throw error;
      }
    } finally {
      this.#busy = false;
      this.#target = null;
    }
  }
}

async function readBoundedBody(req, maxBytes = 512, timeoutMs = 10_000) {
  const lengthHeader = req.headers["content-length"];
  if (lengthHeader !== undefined) {
    if (!/^\d+$/.test(String(lengthHeader).trim()) || Number(lengthHeader) > maxBytes) {
      throw Object.assign(new Error("Body too large"), { statusCode: 413 });
    }
  }
  return new Promise((resolveBody, reject) => {
    let bytes = 0;
    let body = "";
    const timer = setTimeout(() => {
      reject(Object.assign(new Error("Request timeout"), { statusCode: 408 }));
    }, timeoutMs);
    const cleanup = () => clearTimeout(timer);
    req.on("data", (chunk) => {
      bytes += chunk.length;
      if (bytes > maxBytes) {
        cleanup();
        req.pause();
        reject(Object.assign(new Error("Body too large"), { statusCode: 413 }));
        return;
      }
      body += chunk.toString("utf8");
    });
    req.on("end", () => {
      cleanup();
      resolveBody(body);
    });
    req.on("error", (err) => {
      cleanup();
      reject(err);
    });
  });
}

function normalizeOrigin(value) {
  if (typeof value !== "string" || !value.trim()) return null;
  const trimmed = value.trim();
  const lower = trimmed.toLowerCase();
  if (NATIVE_WEBVIEW_ORIGINS.has(lower)) return lower;
  try {
    const parsed = new URL(trimmed);
    if (!parsed.origin || parsed.origin === "null") return null;
    return parsed.origin.toLowerCase();
  } catch {
    return null;
  }
}

function isAllowedControlOrigin(originHeader, hostHeader, allowedOrigins, allowNative = false) {
  if (!originHeader) return false;
  const normalized = normalizeOrigin(originHeader);
  if (!normalized) return false;
  if (allowedOrigins.has(normalized)) return true;
  if (allowNative) {
    if (NATIVE_WEBVIEW_ORIGINS.has(normalized)) return true;
    try {
      const originUrl = new URL(normalized);
      if (
        originUrl.protocol === "http:" &&
        (originUrl.hostname === "localhost" || originUrl.hostname === "127.0.0.1")
      ) {
        return true;
      }
    } catch {
      return false;
    }
  }
  if (hostHeader) {
    try {
      const originUrl = new URL(normalized);
      if (originUrl.host.toLowerCase() === hostHeader.toLowerCase()) {
        if (originUrl.protocol === "https:") return true;
        if (originUrl.protocol === "http:") return true;
      }
    } catch {
      return false;
    }
  }
  return false;
}

function createUserVerifier(databasePath, userExistsOverride) {
  if (userExistsOverride) return userExistsOverride;
  const cache = new Map();
  return (userId) => {
    const now = Date.now();
    const cachedUntil = cache.get(userId);
    if (cachedUntil && cachedUntil > now) return true;
    if (!databasePath || !existsSync(databasePath)) return false;
    let db;
    try {
      db = new DatabaseSync(databasePath, { readOnly: true });
      db.exec("PRAGMA busy_timeout = 1000;");
      const row = db.prepare("SELECT 1 FROM users WHERE id = ?").get(userId);
      if (row) {
        cache.set(userId, now + 120_000);
        return true;
      }
      return false;
    } catch {
      // During brief SQLite lock contention mid-switch, trust cached entry if recently verified.
      return Boolean(cachedUntil && cachedUntil + 300_000 > now);
    } finally {
      try {
        db?.close();
      } catch {}
    }
  };
}

function formatRelease(info) {
  if (!info) return "Version unavailable";
  const match = /^(?:rust-)?([a-f0-9]{16})-([0-9]{13})$/.exec(info.buildId ?? "");
  const build = match ? `${match[1].slice(0, 8)} · ${new Date(Number(match[2])).toISOString().slice(0, 16).replace("T", " ")} UTC` : null;
  return [info.version, build].filter(Boolean).join(" · ") || "Version unavailable";
}

function renderRecoveryHtml({ status, user, csrf, notice, isError, nonce }) {
  const activeLabel = status.switching
    ? `Switching to ${status.target === "rust" ? "Rust" : "TypeScript"}…`
    : { ts: "TypeScript", rust: "Rust" }[status.active] ?? "Offline";
  const statusDetail = status.switching
    ? status.phaseLabel || "Switch in progress…"
    : user && status.lastError
      ? status.lastError
      : "";
  const refreshTag = status.switching ? '<meta http-equiv="refresh" content="2">' : "";
  const authFields = user
    ? `<input type="hidden" name="csrf" value="${escapeHtml(csrf)}">
       <p class="signed-in">Signed in as <strong>${escapeHtml(user.username)}</strong> — one-click switching enabled.</p>`
    : `<label>Recovery key<input name="key" type="password" required autocomplete="off" maxlength="64" placeholder="64-character recovery key"></label>`;
  const tsPrimary = status.active !== "ts";
  const { ts, rust, stagedRust, rustAvailable = true } = status.releases ?? {};
  const update = stagedRust && (status.active !== "rust" || stagedRust.buildId !== rust?.buildId);
  const rustChoice = status.active === "rust" ? rust : stagedRust ?? rust;
  return `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">${refreshTag}
<title>Jait gateway switch &amp; recovery</title>
<style>
  body{margin:0;background:#121417;color:#f5f6f7;font:15px/1.55 system-ui,-apple-system,sans-serif}
  main{max-width:28rem;margin:8vh auto;padding:24px}
  small{color:#8edcca;font-weight:600;letter-spacing:.04em}
  h1{font-size:26px;margin:6px 0 12px}
  p{color:#c1c6ce;margin:10px 0}
  a{color:#a5ecda;text-decoration:none}a:hover{text-decoration:underline}
  .notice{padding:12px 14px;border-radius:10px;margin:14px 0;background:${isError ? "#3a1e22" : "#18332c"};border:1px solid ${isError ? "#8c3d46" : "#2f6b5b"};color:#f5f6f7}
  .releases{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,11rem),1fr));gap:10px;margin:16px 0}
  .releases div{border:1px solid #474e58;border-radius:10px;padding:10px 12px;min-width:0}
  .releases dt{font-weight:600}.releases dd{margin:4px 0 0;color:#c1c6ce;overflow-wrap:anywhere}
  .signed-in{font-size:13px;color:#9de2cf}
  label{display:block;font-size:13px;color:#c1c6ce;margin-bottom:14px}
  input[type=password]{font:inherit;box-sizing:border-box;border-radius:10px;padding:11px 12px;width:100%;margin-top:6px;border:1px solid #474e58;background:#20242a;color:#f5f6f7}
  .actions{display:flex;flex-direction:column;gap:10px;margin:16px 0}
  button{font:inherit;box-sizing:border-box;border-radius:10px;padding:12px 14px;width:100%;border:1px solid #474e58;background:#20242a;color:#f5f6f7;cursor:pointer;font-weight:600}
  button.primary{background:#a5ecda;border-color:#a5ecda;color:#152822}
  button:disabled{opacity:.55;cursor:not-allowed}
</style></head><body><main>
  <small>JAIT / GATEWAY SWITCH</small>
  <h1>Gateway · ${escapeHtml(activeLabel)}</h1>
  ${notice ? `<div class="notice">${escapeHtml(notice)}</div>` : ""}
  ${statusDetail && statusDetail !== notice ? `<div class="notice">${escapeHtml(statusDetail)}</div>` : ""}
  <p>Switch this gateway on the fly between TypeScript and Rust. Active streams will reconnect after switching. Both gateways share the same database.</p>
  <dl class="releases" id="gateway-releases" aria-live="polite">
    <div><dt>TypeScript${status.active === "ts" ? " · Running" : ""}</dt><dd>${escapeHtml(formatRelease(ts))}</dd></div>
    <div><dt>Rust${status.active === "rust" ? " · Running" : update ? " · Update ready" : ""}</dt><dd>${rustAvailable || rustChoice ? escapeHtml(formatRelease(rustChoice)) : "Latest build unavailable. Deploy Rust again."}</dd>
    ${status.active === "rust" && update ? `<dd>Update ready · ${escapeHtml(formatRelease(stagedRust))}<br>Switch to TypeScript, then back to Rust to use it.</dd>` : ""}</div>
  </dl>
  <form method="post" action="${GATEWAY_SWITCH_PATH}">
    ${authFields}
    <div class="actions">
      <button name="target" value="ts" class="${tsPrimary ? "primary" : ""}" ${status.switching ? "disabled" : ""}>Use TypeScript${status.active === "ts" ? " (active)" : ""}</button>
      <button name="target" value="rust" class="${!tsPrimary ? "primary" : ""}" ${status.switching || !rustAvailable ? "disabled" : ""}>Use Rust${status.active === "rust" ? " (active)" : ""}</button>
    </div>
  </form>
  <p><a href="/">← Open Jait</a></p>
  <p style="font-size:13px">Bookmark <code>${GATEWAY_SWITCH_PATH}</code> to switch back to TypeScript even if Rust cannot render the UI.</p>
</main>
${nonce ? `<script nonce="${nonce}">
  async function refreshReleases() {
    if (document.hidden) return;
    try {
      const response = await fetch(${JSON.stringify(GATEWAY_SWITCH_PATH)}, { signal: AbortSignal.timeout(5000) });
      if (!response.ok) return;
      const page = new DOMParser().parseFromString(await response.text(), "text/html");
      const button = 'button[value="rust"]';
      if (page.querySelector(button)) document.querySelector(button).disabled = page.querySelector(button).disabled;
      const next = page.getElementById("gateway-releases");
      const current = document.getElementById("gateway-releases");
      if (next && !current.isEqualNode(next)) current.replaceWith(next);
    } catch { /* Refresh will retry on the next interval. */ }
  }
  setInterval(refreshReleases, 10000);
</script>` : ""}
</body></html>`;
}

export function createGatewaySwitchServer({
  controller,
  backendPort,
  jwtSecret,
  recoveryKey,
  databasePath,
  allowedOrigins = [],
  userExists,
}) {
  const originSet = new Set();
  for (const item of allowedOrigins) {
    const norm = normalizeOrigin(item);
    if (norm) originSet.add(norm);
  }
  const verifyUserExists = createUserVerifier(databasePath, userExists);

  function resolveAuthenticatedRequest(req) {
    const bearer = extractBearer(req.headers.authorization);
    if (bearer) {
      const user = verifySwitchJwt(bearer, jwtSecret);
      if (user && verifyUserExists(user.id)) return { user, via: "bearer" };
      return null;
    }
    const cookies = parseCookies(req.headers.cookie);
    const cookieToken = cookies[AUTH_COOKIE_NAME];
    if (cookieToken) {
      const user = verifySwitchJwt(cookieToken, jwtSecret);
      if (user && verifyUserExists(user.id)) return { user, via: "cookie" };
    }
    return null;
  }

  function applyCorsHeaders(req, res, allowNative = false) {
    const origin = req.headers.origin;
    if (!origin) return;
    if (isAllowedControlOrigin(origin, req.headers.host, originSet, allowNative)) {
      res.setHeader("Access-Control-Allow-Origin", origin);
      res.setHeader("Access-Control-Allow-Credentials", "true");
      res.setHeader("Vary", "Origin");
    }
  }

  function sendJson(res, statusCode, payload) {
    res.setHeader("Cache-Control", "no-store");
    res.setHeader("Content-Type", "application/json; charset=utf-8");
    res.writeHead(statusCode);
    res.end(JSON.stringify(payload));
  }

  async function handleControlRoute(req, res) {
    let reqUrl;
    try {
      reqUrl = new URL(req.url, "http://gateway.local");
    } catch {
      res.writeHead(400).end("Bad Request");
      return;
    }
    const pathname = reqUrl.pathname;

    // Handle CORS preflight for JSON control API routes (supports Tauri & Capacitor native clients).
    if (req.method === "OPTIONS" && (pathname === GATEWAY_SWITCH_STATUS_PATH || pathname === GATEWAY_SWITCH_ACTION_PATH)) {
      const origin = req.headers.origin;
      if (!origin || !isAllowedControlOrigin(origin, req.headers.host, originSet, true)) {
        res.writeHead(403).end();
        return;
      }
      res.writeHead(204, {
        "Access-Control-Allow-Origin": origin,
        "Access-Control-Allow-Credentials": "true",
        "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
        "Access-Control-Allow-Headers": "Authorization, Content-Type, X-Jait-Switch",
        "Access-Control-Max-Age": "600",
        Vary: "Origin",
      });
      res.end();
      return;
    }

    if (pathname === GATEWAY_SWITCH_STATUS_PATH) {
      if (req.method !== "GET") {
        sendJson(res, 405, { error: "method_not_allowed" });
        return;
      }
      const auth = resolveAuthenticatedRequest(req);
      applyCorsHeaders(req, res, auth?.via === "bearer" || !auth);
      if (!auth) {
        sendJson(res, 401, { error: "login_required" });
        return;
      }
      if (
        auth.via === "cookie" &&
        req.headers.origin &&
        !isAllowedControlOrigin(req.headers.origin, req.headers.host, originSet, false)
      ) {
        sendJson(res, 403, { error: "origin_forbidden" });
        return;
      }
      sendJson(res, 200, { ...controller.status(), user: auth.user });
      return;
    }

    if (pathname === GATEWAY_SWITCH_ACTION_PATH) {
      if (req.method !== "POST") {
        sendJson(res, 405, { error: "method_not_allowed" });
        return;
      }
      const auth = resolveAuthenticatedRequest(req);
      applyCorsHeaders(req, res, auth?.via === "bearer");
      if (!auth) {
        sendJson(res, 401, { error: "login_required" });
        return;
      }
      if (String(req.headers["x-jait-switch"] ?? "").trim() !== "1") {
        sendJson(res, 403, { error: "missing_switch_header" });
        return;
      }
      if (auth.via === "cookie") {
        const origin = req.headers.origin;
        const secFetchSite = String(req.headers["sec-fetch-site"] ?? "").toLowerCase();
        const originOk = origin
          ? isAllowedControlOrigin(origin, req.headers.host, originSet, false)
          : secFetchSite === "same-origin";
        if (!originOk) {
          sendJson(res, 403, { error: "origin_forbidden" });
          return;
        }
      }
      let rawBody;
      try {
        rawBody = await readBoundedBody(req, 256);
      } catch (err) {
        sendJson(res, err.statusCode ?? 400, { error: "invalid_body" });
        return;
      }
      let parsed;
      try {
        parsed = JSON.parse(rawBody || "{}");
      } catch {
        sendJson(res, 400, { error: "invalid_json" });
        return;
      }
      const target = parsed?.target;
      if (target !== "ts" && target !== "rust") {
        sendJson(res, 400, { error: "invalid_target" });
        return;
      }
      if (controller.switching) {
        sendJson(res, 409, { ok: false, error: "Switch already in progress", ...controller.status() });
        return;
      }
      if (controller.active === target) {
        sendJson(res, 200, { ok: true, alreadyActive: true, ...controller.status() });
        return;
      }
      controller.startSwitch(target);
      sendJson(res, 202, { ok: true, accepted: true, ...controller.status() });
      return;
    }

    if (pathname === GATEWAY_SWITCH_PATH) {
      const releaseNonce = req.method === "GET" ? randomBytes(18).toString("base64") : null;
      res.setHeader("Cache-Control", "no-store");
      res.setHeader(
        "Content-Security-Policy",
        `default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'${releaseNonce ? `; script-src 'nonce-${releaseNonce}'; connect-src 'self'` : ""}`,
      );
      res.setHeader("Referrer-Policy", "same-origin");
      res.setHeader("X-Robots-Tag", "noindex");
      res.setHeader("X-Frame-Options", "DENY");
      res.setHeader("Content-Type", "text/html; charset=utf-8");

      const auth = resolveAuthenticatedRequest(req);
      const cookieUser = auth?.via === "cookie" ? auth.user : null;

      if (req.method === "GET") {
        const switched = reqUrl.searchParams.get("switched");
        if (reqUrl.search && !["?switched=ts", "?switched=rust"].includes(reqUrl.search)) {
          res.writeHead(403).end("Access denied");
          return;
        }
        const status = controller.status();
        const notice =
          switched && switched === status.active
            ? `Switched to ${switched === "rust" ? "Rust" : "TypeScript"}. Return to Jait and reload.`
            : "";
        const csrf = cookieUser ? csrfTokenFor(jwtSecret, cookieUser.id, currentCsrfBucket()) : "";
        res.writeHead(200);
        res.end(renderRecoveryHtml({ status, user: cookieUser, csrf, notice, isError: false, nonce: releaseNonce }));
        return;
      }

      if (req.method === "POST") {
        const contentType = String(req.headers["content-type"] ?? "")
          .split(";")[0]
          .trim()
          .toLowerCase();
        if (
          contentType !== "application/x-www-form-urlencoded" ||
          !isAllowedControlOrigin(req.headers.origin, req.headers.host, originSet, false)
        ) {
          res.writeHead(403).end("Access denied");
          return;
        }
        let body;
        try {
          body = await readBoundedBody(req, 512);
        } catch {
          res.writeHead(403).end("Access denied");
          return;
        }
        const params = new URLSearchParams(body);
        const target = params.get("target");
        if (target !== "ts" && target !== "rust") {
          res.writeHead(403).end("Access denied");
          return;
        }
        const providedKey = params.get("key") ?? "";
        const providedCsrf = params.get("csrf") ?? "";
        const keyAuthorized =
          typeof recoveryKey === "string" &&
          /^[a-f0-9]{64}$/.test(recoveryKey) &&
          providedKey.length === 64 &&
          timingSafeEqual(Buffer.from(providedKey, "utf8"), Buffer.from(recoveryKey, "utf8"));
        const sessionAuthorized = Boolean(cookieUser && verifyCsrfToken(providedCsrf, jwtSecret, cookieUser.id));
        if (!keyAuthorized && !sessionAuthorized) {
          res.writeHead(403).end("Access denied");
          return;
        }
        try {
          await controller.switchTo(target);
          res.writeHead(303, { Location: `${GATEWAY_SWITCH_PATH}?switched=${target}` });
          res.end();
        } catch {
          const status = controller.status();
          const csrf = cookieUser ? csrfTokenFor(jwtSecret, cookieUser.id, currentCsrfBucket()) : "";
          res.writeHead(503);
          res.end(
            renderRecoveryHtml({
              status,
              user: cookieUser,
              csrf,
              notice: "Switch failed. Check the active gateway below before retrying.",
              isError: true,
            }),
          );
        }
        return;
      }

      res.writeHead(405).end("Method Not Allowed");
      return;
    }

    res.writeHead(403).end("Access denied");
  }

  function proxyOptions(req) {
    const headers = endToEndHeaders(req.headers);
    if (req.headers.host) headers.host = req.headers.host;
    const remote = req.socket?.remoteAddress;
    if (remote && !headers["x-forwarded-for"]) {
      headers["x-forwarded-for"] = remote;
    }
    return {
      hostname: "127.0.0.1",
      port: backendPort,
      method: req.method,
      path: req.url,
      headers,
      agent: false,
    };
  }

  function sendUnavailable(req, res) {
    if (res.headersSent) return res.destroy();
    const status = controller.status();
    const accept = String(req.headers.accept ?? "");
    const wantsJson =
      req.url?.startsWith("/api/") ||
      req.url === "/health" ||
      req.url?.startsWith("/health?") ||
      (accept.includes("application/json") && !accept.includes("text/html"));
    if (wantsJson) {
      res.writeHead(503, {
        "Cache-Control": "no-store",
        "Retry-After": "2",
        "Content-Type": "application/json; charset=utf-8",
      });
      res.end(
        JSON.stringify({
          error: status.switching ? "GATEWAY_SWITCHING" : "GATEWAY_UNAVAILABLE",
          switching: status.switching,
          active: status.active,
          phaseLabel: status.phaseLabel,
          recoveryPath: GATEWAY_SWITCH_PATH,
        }),
      );
      return;
    }
    const refresh = status.switching ? '<meta http-equiv="refresh" content="2">' : "";
    const title = status.switching ? "Switching gateway…" : "Gateway unavailable";
    const bodyText = status.switching
      ? status.phaseLabel || "Switching between TypeScript and Rust…"
      : "The active gateway is not responding. You can switch back to TypeScript immediately from recovery.";
    res.writeHead(503, {
      "Cache-Control": "no-store",
      "Retry-After": "2",
      "Content-Type": "text/html; charset=utf-8",
    });
    res.end(
      `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">${refresh}<title>${title}</title><style>body{margin:0;background:#121417;color:#f5f6f7;font:16px/1.5 system-ui}main{max-width:26rem;margin:10vh auto;padding:24px}a{color:#a5ecda;font-weight:600}</style></head><body><main><h1>${title}</h1><p>${escapeHtml(bodyText)}</p><p><a href="${GATEWAY_SWITCH_PATH}">Open gateway switch &amp; recovery →</a></p></main></body></html>`,
    );
  }

  const server = createServer((req, res) => {
    req.socket?.setNoDelay?.(true);
    if (!req.url?.startsWith("/")) {
      res.writeHead(400).end("Bad Request");
      return;
    }
    if (req.url === "/_jait" || req.url.startsWith("/_jait/")) {
      handleControlRoute(req, res).catch((err) => {
        console.error("[gateway-switch] Control route error:", err);
        if (!res.headersSent) res.writeHead(500).end("Internal error");
        else res.destroy();
      });
      return;
    }
    if (!controller.active) {
      sendUnavailable(req, res);
      return;
    }
    const upstream = request(proxyOptions(req), (response) => {
      res.writeHead(response.statusCode ?? 502, endToEndHeaders(response.headers));
      res.flushHeaders();
      response.on("error", () => res.destroy()).pipe(res);
    });
    upstream.setTimeout(0);
    upstream.on("error", () => sendUnavailable(req, res));
    res.on("close", () => {
      if (!res.writableEnded) upstream.destroy();
    });
    req.on("error", () => upstream.destroy()).pipe(upstream);
  });

  // Never kill long-lived SSE chat streams after Node's default 5-minute requestTimeout.
  server.requestTimeout = 0;
  server.headersTimeout = 60_000;
  server.keepAliveTimeout = 65_000;

  server.on("upgrade", (req, socket, head) => {
    socket.setNoDelay?.(true);
    const contentLength = req.headers["content-length"];
    if (
      !req.url?.startsWith("/") ||
      req.url === "/_jait" ||
      req.url.startsWith("/_jait/") ||
      req.method !== "GET" ||
      req.headers.upgrade?.toLowerCase() !== "websocket" ||
      (contentLength && contentLength !== "0") ||
      req.headers["transfer-encoding"]
    ) {
      socket.destroy();
      return;
    }
    if (!controller.active) {
      socket.end("HTTP/1.1 503 Service Unavailable\r\nRetry-After: 2\r\nConnection: close\r\n\r\n");
      return;
    }
    const opts = proxyOptions(req);
    const upstream = request({
      ...opts,
      headers: { ...opts.headers, connection: "Upgrade", upgrade: "websocket" },
    });
    upstream.setTimeout(0);
    upstream.on("upgrade", (response, peer, initial) => {
      peer.setNoDelay?.(true);
      if (socket.destroyed) return peer.destroy();
      peer.on("error", () => socket.destroy());
      peer.on("close", () => socket.destroy());
      socket.on("close", () => peer.destroy());
      socket.write("HTTP/1.1 101 Switching Protocols\r\n");
      for (let i = 0; i < response.rawHeaders.length; i += 2) {
        socket.write(`${response.rawHeaders[i]}: ${response.rawHeaders[i + 1]}\r\n`);
      }
      socket.write("\r\n");
      if (initial.length) socket.write(initial);
      if (head.length) peer.write(head);
      peer.pipe(socket).pipe(peer);
    });
    upstream.on("response", (response) => {
      response.destroy();
      socket.destroy();
    });
    upstream.on("error", () => socket.destroy());
    socket.on("error", () => upstream.destroy());
    socket.on("close", () => upstream.destroy());
    upstream.end();
  });

  return server;
}

function ensureRecoveryKey(stateDir) {
  const keyPath = join(stateDir, "gateway-switch-recovery.key");
  if (existsSync(keyPath)) {
    const existing = readFileSync(keyPath, "utf8").trim();
    if (/^[a-f0-9]{64}$/.test(existing)) return { key: existing, keyPath };
  }
  const key = randomBytes(32).toString("hex");
  mkdirSync(stateDir, { recursive: true, mode: 0o700 });
  writeFileSync(keyPath, `${key}\n`, { mode: 0o600 });
  return { key, keyPath };
}

function readGatewayPackageVersion(entry) {
  try {
    const pkg = JSON.parse(readFileSync(resolve(dirname(entry), "../../gateway/package.json"), "utf8"));
    return pkg.name === "@jait/gateway" ? pkg.version : null;
  } catch {
    return null;
  }
}

export async function runGatewaySwitchSupervisor({
  jaitBin,
  envPath,
  host = "0.0.0.0",
  port = 8000,
}) {
  const rustReleasesRoot = process.env.JAIT_GATEWAY_SWITCH_RUST_RELEASES?.trim();
  const stateDir = process.env.JAIT_STATE_DIR?.trim() || join(homedir(), ".jait");
  mkdirSync(stateDir, { recursive: true });
  const databasePath = process.env.JAIT_DB_PATH?.trim() || join(stateDir, "data", "jait.db");
  const backendPort = Number(
    process.env.JAIT_GATEWAY_SWITCH_BACKEND_PORT?.trim() || (port === 18000 ? 18001 : 18000),
  );
  const jwtSecret = process.env.JWT_SECRET?.trim() || randomBytes(32).toString("hex");
  const webDir = resolveWebDir(__dirname);
  const projectRoot =
    process.env.JAIT_RUST_PROJECT_ROOT?.trim() ||
    process.env.JAIT_GATEWAY_SWITCH_PROJECT_ROOT?.trim() ||
    homedir();
  const { key: recoveryKey, keyPath } = ensureRecoveryKey(stateDir);
  const allowedOrigins = [
    ...(process.env.CORS_ORIGIN?.split(",") ?? []),
    process.env.JAIT_PUBLIC_URL,
    process.env.JAIT_AUTH_ORIGIN,
    ...(process.env.JAIT_GATEWAY_SWITCH_ORIGINS?.split(",") ?? []),
  ].filter(Boolean);

  const tsArgs = [jaitBin];
  if (envPath) tsArgs.push("--env", envPath);
  tsArgs.push("--host", "127.0.0.1", "--port", String(backendPort));

  const controller = new GatewaySwitchController({
    stateDir,
    databasePath,
    rustReleasesRoot,
    tsVersion: readGatewayPackageVersion(jaitBin),
    tsArgs,
    backendPort,
    baseEnv: process.env,
    jwtSecret,
    webDir,
    projectRoot,
  });

  const front = createGatewaySwitchServer({
    controller,
    backendPort,
    jwtSecret,
    recoveryKey,
    databasePath,
    allowedOrigins,
  });

  front.listen(port, host);
  await once(front, "listening");
  console.log(
    `[gateway-switch] Front listening on http://${host}:${port} (backend loopback 127.0.0.1:${backendPort})`,
  );
  console.log(`[gateway-switch] Recovery page: ${GATEWAY_SWITCH_PATH} (fallback key: ${keyPath})`);
  console.log(`[gateway-switch] Rust releases: ${rustReleasesRoot ?? "unavailable"}`);

  let stopping = false;
  async function shutdown(signal) {
    if (stopping) return;
    stopping = true;
    console.log(`[gateway-switch] Received ${signal}; stopping active gateway…`);
    front.closeAllConnections?.();
    front.close();
    try {
      await controller.switchTo("off");
    } catch (err) {
      console.error("[gateway-switch] Error during shutdown:", err);
    }
    process.exit(0);
  }
  process.once("SIGINT", () => void shutdown("SIGINT"));
  process.once("SIGTERM", () => void shutdown("SIGTERM"));

  const initialTarget = resolveInitialGatewayTarget(stateDir, process.env);
  try {
    await controller.switchTo(initialTarget);
    console.log(`[gateway-switch] Active gateway: ${controller.active}`);
  } catch (err) {
    console.error("[gateway-switch] Initial gateway start failed:", err);
    if (!controller.active) {
      front.closeAllConnections?.();
      front.close();
      process.exit(1);
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === __filename) {
  const [, , action, dbPath] = process.argv;
  if (action === "--ensure-rust-index" && dbPath) {
    ensureRustHistoryIndex(dbPath);
    process.exit(0);
  }
  if (action === "--seal-rust-history" && dbPath) {
    sealRustHistory(dbPath);
    process.exit(0);
  }
  console.error("Usage: gateway-switch-supervisor.mjs <--ensure-rust-index|--seal-rust-history> <dbPath>");
  process.exit(1);
}
