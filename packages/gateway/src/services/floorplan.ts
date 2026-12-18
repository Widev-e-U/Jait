import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, readFile, stat, writeFile } from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

/**
 * Floorplan integration.
 *
 * The upstream project (github.com/haydenschmitty/floorplan) ships a skill
 * bundle: `scripts/*.mjs` scan a repo and build a self-contained interactive
 * map page, `assets/*` hold the viewer, and `references/*` document the file
 * formats the model has to produce. We vendor that bundle at
 * `packages/gateway/skills/floorplan` so a single copy drives both the agent
 * skill and the gateway build pipeline.
 */

const HERE = dirname(fileURLToPath(import.meta.url));

/** Map directory name inside a project, matching upstream's convention. */
export const FLOORPLAN_DIR = "floorplan";

export const DEFAULT_FLOORPLAN_SKILL_DIR = resolve(
  HERE,
  "..",
  "..",
  "skills",
  "floorplan",
);

export interface FloorplanRunResult {
  ok: boolean;
  durationMs: number;
  output: string;
  exitCode: number | null;
}

export interface FloorplanCounts {
  files: number;
  edges: number;
  endpoints: number;
  subsystems: number;
  modules: number;
  risks: number;
}

export interface FloorplanStatus {
  projectRoot: string;
  mapDir: string;
  hasScan: boolean;
  scanAt: string | null;
  hasArchitecture: boolean;
  hasMap: boolean;
  builtAt: string | null;
  sizeBytes: number;
  title: string | null;
  description: string | null;
  counts: FloorplanCounts;
  /** True when a scan exists but the model still has to write architecture.json. */
  needsArchitecture: boolean;
}

export interface FloorplanServiceOptions {
  skillDir?: string;
  nodeBin?: string;
  scanTimeoutMs?: number;
  buildTimeoutMs?: number;
  maxOutputChars?: number;
}

interface FloorplanPaths {
  root: string;
  mapDir: string;
  scanFile: string;
  architectureFile: string;
  graphFile: string;
  indexFile: string;
  flowsFile: string;
  dismissedFile: string;
}

const EMPTY_COUNTS: FloorplanCounts = {
  files: 0,
  edges: 0,
  endpoints: 0,
  subsystems: 0,
  modules: 0,
  risks: 0,
};

export class FloorplanService {
  private readonly skillDir: string;
  private readonly nodeBin: string;
  private readonly scanTimeoutMs: number;
  private readonly buildTimeoutMs: number;
  private readonly maxOutputChars: number;
  private readonly running = new Map<string, Promise<FloorplanRunResult>>();

  constructor(options: FloorplanServiceOptions = {}) {
    this.skillDir = options.skillDir ?? process.env.JAIT_FLOORPLAN_SKILL_DIR ?? DEFAULT_FLOORPLAN_SKILL_DIR;
    this.nodeBin = options.nodeBin ?? process.execPath;
    this.scanTimeoutMs = options.scanTimeoutMs ?? 15 * 60_000;
    this.buildTimeoutMs = options.buildTimeoutMs ?? 10 * 60_000;
    this.maxOutputChars = options.maxOutputChars ?? 20_000;
  }

  paths(projectRoot: string): FloorplanPaths {
    const root = resolve(projectRoot);
    const mapDir = join(root, FLOORPLAN_DIR);
    return {
      root,
      mapDir,
      scanFile: join(mapDir, ".cache", "scan.json"),
      architectureFile: join(mapDir, "architecture.json"),
      graphFile: join(mapDir, "graph.json"),
      indexFile: join(mapDir, "index.html"),
      flowsFile: join(mapDir, "custom-flows.json"),
      dismissedFile: join(mapDir, "health-dismissed.json"),
    };
  }

  async status(projectRoot: string): Promise<FloorplanStatus> {
    const paths = this.paths(projectRoot);
    const [scan, architecture, graph, index] = await Promise.all([
      readJson<{ generatedAt?: string; files?: unknown[]; edges?: unknown[]; routes?: unknown[] }>(paths.scanFile),
      readJson<{ title?: string; description?: string; subsystems?: unknown[]; modules?: unknown[] }>(
        paths.architectureFile,
      ),
      readJson<{ generatedAt?: string; subsystems?: unknown[]; modules?: unknown[]; risks?: unknown[] }>(
        paths.graphFile,
      ),
      statOrNull(paths.indexFile),
    ]);

    const counts: FloorplanCounts = {
      ...EMPTY_COUNTS,
      files: scan?.files?.length ?? 0,
      edges: scan?.edges?.length ?? 0,
      endpoints: scan?.routes?.length ?? 0,
      subsystems: graph?.subsystems?.length ?? architecture?.subsystems?.length ?? 0,
      modules: graph?.modules?.length ?? architecture?.modules?.length ?? 0,
      risks: graph?.risks?.length ?? 0,
    };

    return {
      projectRoot: paths.root,
      mapDir: paths.mapDir,
      hasScan: Boolean(scan),
      scanAt: scan?.generatedAt ?? null,
      hasArchitecture: Boolean(architecture),
      hasMap: Boolean(index) && Boolean(graph),
      builtAt: graph?.generatedAt ?? (index ? index.mtime.toISOString() : null),
      sizeBytes: index?.size ?? 0,
      title: architecture?.title ?? null,
      description: architecture?.description ?? null,
      counts,
      needsArchitecture: Boolean(scan) && !architecture,
    };
  }

  /** Run scan.mjs so the agent (or a follow-up build) has a fresh worksheet. */
  async scan(projectRoot: string): Promise<FloorplanRunResult> {
    const { root, mapDir } = this.paths(projectRoot);
    await mkdir(join(mapDir, ".cache"), { recursive: true });
    return this.runScript("scan.mjs", [root], root, this.scanTimeoutMs);
  }

  /** Build graph.json + index.html from architecture.json and the cached scan. */
  async build(projectRoot: string, options: { claudeMd?: boolean } = {}): Promise<FloorplanRunResult> {
    const { root, mapDir } = this.paths(projectRoot);
    const args = [root];
    if (options.claudeMd) args.push("--claude-md");
    await mkdir(mapDir, { recursive: true });
    const result = await this.runScript("build.mjs", args, root, this.buildTimeoutMs);
    return result;
  }

  /** Scan then build. Used by the "refresh map" action. */
  async refresh(projectRoot: string, options: { claudeMd?: boolean } = {}): Promise<FloorplanRunResult> {
    const started = Date.now();
    const scan = await this.scan(projectRoot);
    if (!scan.ok) {
      return { ...scan, durationMs: Date.now() - started };
    }
    const build = await this.build(projectRoot, options);
    return { ...build, durationMs: Date.now() - started };
  }

  /**
   * Run a scan + build at most once at a time per project. Two concurrent
   * builds would race on floorplan/.cache/scan.json and graph.json.
   */
  private runScript(
    script: string,
    args: string[],
    cwd: string,
    timeoutMs: number,
  ): Promise<FloorplanRunResult> {
    const key = `${this.paths(cwd).root}::${script}`;
    const existing = this.running.get(key);
    if (existing) return existing;

    const promise = this.spawnScript(script, args, cwd, timeoutMs).finally(() => {
      this.running.delete(key);
    });
    this.running.set(key, promise);
    return promise;
  }

  private spawnScript(
    script: string,
    args: string[],
    cwd: string,
    timeoutMs: number,
  ): Promise<FloorplanRunResult> {
    return this.runNode(join(this.skillDir, "scripts", script), args, cwd, timeoutMs);
  }

  private runNode(
    scriptPath: string,
    args: string[],
    cwd: string,
    timeoutMs: number,
  ): Promise<FloorplanRunResult> {
    const started = Date.now();

    return new Promise((resolvePromise) => {
      const child = spawn(this.nodeBin, [scriptPath, ...args], {
        cwd,
        env: { ...process.env, FORCE_COLOR: "0", NO_COLOR: "1" },
        stdio: ["ignore", "pipe", "pipe"],
        timeout: timeoutMs,
      });

      let output = "";
      const append = (chunk: Buffer) => {
        if (output.length >= this.maxOutputChars) return;
        output += chunk.toString("utf8");
      };
      child.stdout.on("data", append);
      child.stderr.on("data", append);

      let settled = false;
      const finish = (result: FloorplanRunResult) => {
        if (settled) return;
        settled = true;
        resolvePromise(result);
      };

      child.on("error", (error) => {
        finish({
          ok: false,
          durationMs: Date.now() - started,
          output: `${output}\n${error.message}`.trim(),
          exitCode: null,
        });
      });

      child.on("close", (exitCode) => {
        const trimmed = output.trim();
        finish({
          // Upstream scripts exit 0 even when they bail out with a "✗" line,
          // so treat that marker as failure too.
          ok: exitCode === 0 && !/^\s*✗/m.test(trimmed),
          durationMs: Date.now() - started,
          output: trimmed.length > this.maxOutputChars ? trimmed.slice(0, this.maxOutputChars) : trimmed,
          exitCode,
        });
      });
    });
  }

  /** The built page, plus a shim that points its /api calls at our routes. */
  async pageHtml(
    projectRoot: string,
    options: { apiBase: string; token?: string; model?: string; theme?: "dark" | "light" },
  ): Promise<string | null> {
    const { indexFile } = this.paths(projectRoot);
    let html: string;
    try {
      html = await readFile(indexFile, "utf8");
    } catch {
      return null;
    }

    const base = options.apiBase.replace(/\/$/, "");
    const token = options.token ?? "";
    const model = options.model ?? "Jait";
    const embedCss = await this.jaitEmbedCss();
    const embedStyle = embedCss
      ? `<style id="jait-floorplan-embed">\n${embedCss.replace(/<\/style/gi, "")}\n</style>`
      : "";
    const shim = `<script>(function(){
  // Inside Jait's Architecture tab the viewer wears Jait's theme (see
  // assets/jait-embed.css); standalone it keeps its own.
  var embedTheme = ${JSON.stringify(options.theme ?? "")};
  document.documentElement.classList.add("jait-embed");
  document.documentElement.setAttribute(
    "data-jait-theme",
    embedTheme === "light" || embedTheme === "dark"
      ? embedTheme
      : window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark",
  );
  var base = ${JSON.stringify(base)};
  var auth = ${JSON.stringify(token ? `Bearer ${token}` : "")};
  // The viewer keys its "ask" bar off FLOORPLAN_SERVER.cli: setting cli makes
  // it stream questions to our /api/ask instead of looking for the Claude app.
  window.FLOORPLAN_SERVER = Object.assign({}, window.FLOORPLAN_SERVER || {}, {
    apiBase: base,
    engine: "jait",
    cli: true,
    change: false,
    model: ${JSON.stringify(model)},
    token: ${JSON.stringify(token)},
  });
  var projectRoot = ${JSON.stringify(projectRoot)};
  // The viewer builds its own /api URLs without a project, so every rewritten
  // call has to carry the project it belongs to.
  function withProject(url) {
    if (!projectRoot) return url;
    if (/[?&]projectRoot=/.test(url)) return url;
    return url + (url.indexOf("?") >= 0 ? "&" : "?") + "projectRoot=" + encodeURIComponent(projectRoot);
  }
  function prefix(url) {
    if (typeof url !== "string") return url;
    if (url.indexOf("/api/") === 0 && url.indexOf(base + "/") !== 0) return base + withProject(url);
    return url;
  }
  function withAuth(init) {
    var next = Object.assign({}, init || {});
    next.headers = Object.assign({}, next.headers || {});
    if (auth) {
      if (next.headers instanceof Headers) next.headers.set("authorization", auth);
      else next.headers.authorization = auth;
    }
    return next;
  }
  var nativeFetch = window.fetch ? window.fetch.bind(window) : null;
  if (nativeFetch) {
    window.fetch = function(input, init) {
      if (typeof input === "string") {
        var url = prefix(input);
        var sameOriginApi = url.indexOf(base + "/") === 0;
        return nativeFetch(url, sameOriginApi ? withAuth(init) : init);
      }
      return nativeFetch(input, init);
    };
  }
  var NativeEventSource = window.EventSource;
  if (NativeEventSource) {
    window.EventSource = function(url, config) {
      return new NativeEventSource(prefix(url), config);
    };
    window.EventSource.prototype = NativeEventSource.prototype;
  }
  if (navigator.sendBeacon) {
    var nativeBeacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = function(url, data) { return nativeBeacon(prefix(url), data); };
  }
})();</script>`;

    if (/<head[^>]*>/i.test(html)) {
      return html.replace(/<head[^>]*>/i, (match) => `${match}\n${embedStyle}\n${shim}`);
    }
    return `${embedStyle}\n${shim}\n${html}`;
  }

  /** Jait's embed stylesheet for the viewer, from the skill bundle. Empty when missing. */
  private async jaitEmbedCss(): Promise<string> {
    try {
      return await readFile(join(this.skillDir, "assets", "jait-embed.css"), "utf8");
    } catch {
      return "";
    }
  }

  /**
   * Ask the built map a structured question ("overview", "find", "show",
   * "path"). build.mjs writes query.mjs into the map folder; it reads
   * graph.json directly, so this needs no model.
   */
  async query(projectRoot: string, command: string, args: string[] = []): Promise<string> {
    const { mapDir } = this.paths(projectRoot);
    const script = join(mapDir, "query.mjs");
    if (!(await statOrNull(script))) return "";
    const result = await this.runNode(script, [command, ...args], mapDir, 60_000);
    return result.output;
  }

  /** Restore the architecture file a plan replaced, if the skill kept one. */
  async undoPlan(projectRoot: string): Promise<boolean> {
    const { architectureFile, mapDir } = this.paths(projectRoot);
    const backup = join(mapDir, ".cache", "architecture.prev.json");
    if (!(await statOrNull(backup))) return false;
    await writeFile(architectureFile, await readFile(backup, "utf8"), "utf8");
    return true;
  }

  async readFlows(projectRoot: string): Promise<unknown> {
    const { flowsFile } = this.paths(projectRoot);
    return (await readJson<unknown>(flowsFile)) ?? { flows: [] };
  }

  async writeFlows(projectRoot: string, flows: unknown): Promise<void> {
    const { mapDir, flowsFile } = this.paths(projectRoot);
    await mkdir(mapDir, { recursive: true });
    await writeFile(flowsFile, `${JSON.stringify(flows, null, 2)}\n`, "utf8");
  }

  /**
   * Health findings the user has hidden. The viewer reads and writes a bare
   * list of records (`{ dismissed: [...] }` on disk), and matches records by
   * their `id`, so the whole list round-trips untouched.
   */
  async readDismissed(projectRoot: string): Promise<unknown[]> {
    const { dismissedFile } = this.paths(projectRoot);
    const saved = await readJson<{ dismissed?: unknown[] }>(dismissedFile);
    return Array.isArray(saved?.dismissed) ? saved.dismissed : [];
  }

  async writeDismissed(projectRoot: string, dismissed: unknown[]): Promise<void> {
    const { mapDir, dismissedFile } = this.paths(projectRoot);
    await mkdir(mapDir, { recursive: true });
    await writeFile(dismissedFile, `${JSON.stringify({ dismissed }, null, 2)}\n`, "utf8");
  }

  /** Path of the built map page, for the open-in-new-tab / download actions. */
  async indexHtmlPath(projectRoot: string): Promise<string | null> {
    const { indexFile } = this.paths(projectRoot);
    return (await statOrNull(indexFile)) ? indexFile : null;
  }

  /**
   * A standalone copy of the map page: same viewer, same layout, but only the
   * parts the user picked, and with a policy that lets it contact nothing, so
   * the file works from a mail attachment or a USB stick.
   */
  async exportPage(
    projectRoot: string,
    include: string[],
    extraFlows: unknown[] = [],
  ): Promise<{ html: string; fileName: string } | null> {
    const { indexFile, root } = this.paths(projectRoot);
    const name = basename(root);
    let html: string;
    try {
      html = await readFile(indexFile, "utf8");
    } catch {
      return null;
    }

    const start = html.indexOf(DATA_START);
    const end = start < 0 ? -1 : html.indexOf(";</script>", start);
    if (start < 0 || end < 0) return null;

    let data: Record<string, unknown>;
    try {
      data = JSON.parse(html.slice(start + DATA_START.length, end)) as Record<string, unknown>;
    } catch {
      return null;
    }

    const keep = include.filter((part) => EXPORT_PARTS.includes(part));
    const flows = Array.isArray(data.flows) ? data.flows : [];
    if (keep.includes("flows")) data.flows = [...flows, ...extraFlows];
    else delete data.flows;

    if (!keep.includes("notes")) delete data.notes;
    if (!keep.includes("recent")) delete data.recent;
    if (!keep.includes("health")) delete data.health;

    const meta =
      data.meta && typeof data.meta === "object"
        ? (data.meta as Record<string, unknown>)
        : {};
    meta.root = null;
    meta.exported = new Date().toISOString();
    if (Array.isArray(meta.repos)) {
      meta.repos = meta.repos.map((repo: unknown) => {
        if (!repo || typeof repo !== "object") return repo;
        const copy = { ...(repo as Record<string, unknown>) };
        delete copy.remote;
        return copy;
      });
    }
    data.meta = meta;

    const exported = `${html.slice(0, start)}${DATA_START}${scriptJson(data)}${html.slice(end)}`;
    return {
      html: withExportPolicy(exported),
      fileName: `${name || "floorplan"}-map.html`,
    };
  }
}

const DATA_START = "<script>window.FLOORPLAN = ";
const EXPORT_PARTS = ["flows", "notes", "recent", "health"];
const POLICY_TAG =
  /<meta http-equiv="Content-Security-Policy" data-floorplan-policy="[a-z]+" content="[^"]*">\n?/g;

const JSON_ESCAPES: Record<string, string> = {
  "<": "\\u003c",
  ">": "\\u003e",
  "&": "\\u0026",
  "\u2028": "\\u2028",
  "\u2029": "\\u2029",
};

/** JSON for inside a `<script>` block: same value, with nothing the parser acts on. */
function scriptJson(value: unknown): string {
  return String(JSON.stringify(value) ?? "null").replace(/[<>&\u2028\u2029]/g, (c) => JSON_ESCAPES[c] ?? c);
}

/**
 * The page's Content-Security-Policy is a list of hashes of its own inline
 * scripts, so re-serialising the data changes that script's hash. Recompute
 * the list, and cut the page off from the network: an exported copy talks to
 * nothing.
 */
function withExportPolicy(html: string): string {
  const stripped = html.replace(POLICY_TAG, "");
  const hashes = new Set<string>();
  for (const match of stripped.matchAll(/<script([^>]*)>([\s\S]*?)<\/script>/gi)) {
    if (/\ssrc\s*=/i.test(match[1] ?? "")) continue;
    const body = (match[2] ?? "").replace(/\r\n?/g, "\n");
    hashes.add(`'sha256-${createHash("sha256").update(body, "utf8").digest("base64")}'`);
  }
  const content = [
    "default-src 'none'",
    `script-src ${[...hashes].join(" ") || "'none'"}`,
    "style-src 'unsafe-inline'",
    "img-src data:",
    "font-src data:",
    "connect-src 'none'",
    "worker-src blob:",
    "base-uri 'none'",
    "form-action 'none'",
  ].join("; ");
  const tag = `<meta http-equiv="Content-Security-Policy" data-floorplan-policy="export" content="${content}">`;
  const charset = /<meta charset="utf-8">\n?/i;
  if (charset.test(stripped)) return stripped.replace(charset, (m) => `${m}${tag}\n`);
  if (/<head[^>]*>/i.test(stripped)) return stripped.replace(/<head[^>]*>/i, (m) => `${m}\n${tag}\n`);
  return `${tag}\n${stripped}`;
}

async function readJson<T>(path: string): Promise<T | null> {
  try {
    return JSON.parse(await readFile(path, "utf8")) as T;
  } catch {
    return null;
  }
}
async function statOrNull(path: string): Promise<{ size: number; mtime: Date } | null> {
  try {
    const info = await stat(path);
    if (!info.isFile()) return null;
    return { size: info.size, mtime: info.mtime };
  } catch {
    return null;
  }
}
