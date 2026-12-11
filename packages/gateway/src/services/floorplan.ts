import { spawn } from "node:child_process";
import { mkdir, readFile, stat, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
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
    options: { apiBase: string; token?: string; model?: string },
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
    const shim = `<script>(function(){
  var base = ${JSON.stringify(base)};
  var auth = ${JSON.stringify(token ? `Bearer ${token}` : "")};
  // The viewer keys its "ask" bar off FLOORPLAN_SERVER.cli: setting cli makes
  // it stream questions to our /api/ask instead of looking for the Claude app.
  window.FLOORPLAN_SERVER = Object.assign({}, window.FLOORPLAN_SERVER || {}, {
    apiBase: base,
    cli: true,
    change: false,
    model: ${JSON.stringify(model)},
    token: ${JSON.stringify(token)},
  });
  function prefix(url) {
    if (typeof url !== "string") return url;
    if (url.indexOf("/api/") === 0 && url.indexOf(base + "/") !== 0) return base + url;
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
      return html.replace(/<head[^>]*>/i, (match) => `${match}\n${shim}`);
    }
    return `${shim}\n${html}`;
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

  async readDismissed(projectRoot: string): Promise<unknown> {
    const { dismissedFile } = this.paths(projectRoot);
    return (await readJson<unknown>(dismissedFile)) ?? { ids: [] };
  }

  async writeDismissed(projectRoot: string, dismissed: unknown): Promise<void> {
    const { mapDir, dismissedFile } = this.paths(projectRoot);
    await mkdir(mapDir, { recursive: true });
    await writeFile(dismissedFile, `${JSON.stringify(dismissed, null, 2)}\n`, "utf8");
  }

  /** Path of the built map page, for the open-in-new-tab / download actions. */
  async indexHtmlPath(projectRoot: string): Promise<string | null> {
    const { indexFile } = this.paths(projectRoot);
    return (await statOrNull(indexFile)) ? indexFile : null;
  }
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
