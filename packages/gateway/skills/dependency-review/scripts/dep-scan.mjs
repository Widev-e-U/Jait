#!/usr/bin/env node
/**
 * dep-scan — read-only dependency inventory for the dependency-review skill.
 *
 * Finds package.json, Cargo.toml and requirements*.txt manifests plus their lockfiles
 * (bun.lock, package-lock.json, Cargo.lock), then:
 *   1. fetches registry signals for every direct dependency: latest version, update kind,
 *      deprecation, yanked locked versions and last registry activity;
 *   2. asks OSV (https://osv.dev) about every locked package version, including RustSec
 *      "unmaintained"/"unsound" notices.
 * Writes dep-scan.md and dep-scan.json to --out and prints a short summary.
 *
 * Online mode sends dependency names and versions to npm, crates.io, PyPI and OSV.
 * The script never installs, updates or edits project files.
 *
 * Usage:
 *   node dep-scan.mjs [--root DIR] [--out DIR] [--skip-signals] [--skip-osv]
 *                     [--exclude SUBSTRING]... [--stale-days N]
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve, sep } from "node:path";

const USAGE = "Usage: node dep-scan.mjs [--root DIR] [--out DIR] [--skip-signals] [--skip-osv] [--exclude SUBSTRING]... [--stale-days N]";
const UA = "dep-scan/1.0 (dependency-review skill)";
const SEVERITY_RANK = { critical: 5, high: 4, moderate: 3, medium: 3, unrated: 2, low: 1 };
const progress = (message) => process.stderr.write(`dep-scan: ${message}\n`);

/* ------------------------------------------------------------------ */
/*  Options                                                            */
/* ------------------------------------------------------------------ */

const opts = { root: process.cwd(), out: null, skipSignals: false, skipOsv: false, exclude: [], staleDays: 730 };
const argv = process.argv.slice(2);
for (let i = 0; i < argv.length; i++) {
  const arg = argv[i];
  if (arg === "--root") opts.root = argv[++i];
  else if (arg === "--out") opts.out = argv[++i];
  else if (arg === "--skip-signals") opts.skipSignals = true;
  else if (arg === "--skip-osv") opts.skipOsv = true;
  else if (arg === "--exclude") opts.exclude.push(argv[++i]);
  else if (arg === "--stale-days") opts.staleDays = Number(argv[++i]);
  else if (arg === "-h" || arg === "--help") { console.log(USAGE); process.exit(0); }
  else { console.error(`Unknown argument: ${arg}\n${USAGE}`); process.exit(2); }
}
if (!opts.root || !Number.isFinite(opts.staleDays)) { console.error(USAGE); process.exit(2); }
opts.root = resolve(opts.root);
const today = new Date().toISOString().slice(0, 10);
opts.out = resolve(opts.out ?? join(opts.root, ".jait", "artifacts", "dependency-review", today));

/* ------------------------------------------------------------------ */
/*  Small helpers                                                      */
/* ------------------------------------------------------------------ */

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function fetchJson(url, init = {}, { timeoutMs = 20000, retries = 2 } = {}) {
  for (let attempt = 0; ; attempt++) {
    try {
      const res = await fetch(url, {
        ...init,
        signal: AbortSignal.timeout(timeoutMs),
        headers: { "user-agent": UA, accept: "application/json", ...(init.headers ?? {}) },
      });
      if (res.status === 404) return null;
      if (!res.ok) throw new Error(`HTTP ${res.status} for ${url}`);
      return await res.json();
    } catch (error) {
      if (attempt >= retries) throw error;
      await sleep(1000 * (attempt + 1));
    }
  }
}

async function mapLimit(items, limit, fn) {
  const out = new Array(items.length);
  let next = 0;
  const workers = Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (next < items.length) {
      const index = next++;
      out[index] = await fn(items[index], index);
    }
  });
  await Promise.all(workers);
  return out;
}

function parseVersion(value) {
  const m = String(value ?? "").match(/^v?(\d+)(?:\.(\d+))?(?:\.(\d+))?(?:-([0-9A-Za-z.-]+))?/);
  if (!m) return null;
  return { major: +m[1], minor: m[2] === undefined ? 0 : +m[2], patch: m[3] === undefined ? 0 : +m[3], pre: m[4] ?? null };
}

function compareVersions(a, b) {
  for (const key of ["major", "minor", "patch"]) if (a[key] !== b[key]) return a[key] - b[key];
  if (a.pre && !b.pre) return -1;
  if (!a.pre && b.pre) return 1;
  return String(a.pre ?? "").localeCompare(String(b.pre ?? ""), undefined, { numeric: true });
}

/** Cargo/npm compatibility line: the leftmost non-zero component is breaking. */
function compatLine(v) {
  if (v.major > 0) return `${v.major}`;
  if (v.minor > 0) return `0.${v.minor}`;
  return `0.0.${v.patch}`;
}

function updateKind(current, latest) {
  const c = parseVersion(current);
  const l = parseVersion(latest);
  if (!c || !l) return "unknown";
  if (compareVersions(l, c) <= 0) return "current";
  if (compatLine(l) !== compatLine(c)) return "breaking";
  return l.minor !== c.minor ? "minor" : "patch";
}

function daysSince(iso) {
  const t = Date.parse(iso ?? "");
  return Number.isFinite(t) ? Math.floor((Date.now() - t) / 86400000) : null;
}

const cell = (value) => String(value ?? "").replace(/\|/g, "\\|").replace(/\s+/g, " ").trim();
const toPosix = (p) => p.split(sep).join("/");

/* ------------------------------------------------------------------ */
/*  Discovery                                                          */
/* ------------------------------------------------------------------ */

const SKIP_DIRS = new Set(["node_modules", ".git", "target", "dist", "build", ".jait", "vendor", ".venv", "venv", "__pycache__", ".next", ".turbo"]);

function listFiles(root) {
  try {
    const out = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], {
      cwd: root, encoding: "utf8", maxBuffer: 512 * 1024 * 1024, stdio: ["ignore", "pipe", "ignore"],
    });
    return out.split("\0").filter(Boolean);
  } catch {
    const files = [];
    const walk = (dir, depth) => {
      if (depth > 10) return;
      for (const entry of readdirSync(join(root, dir), { withFileTypes: true })) {
        const rel = dir ? join(dir, entry.name) : entry.name;
        if (entry.isDirectory()) { if (!SKIP_DIRS.has(entry.name)) walk(rel, depth + 1); }
        else if (entry.isFile()) files.push(toPosix(rel));
      }
    };
    walk("", 0);
    return files;
  }
}

const files = listFiles(opts.root)
  .filter((p) => !p.split("/").some((part) => SKIP_DIRS.has(part)))
  .filter((p) => !opts.exclude.some((needle) => p.includes(needle)))
  .filter((p) => existsSync(join(opts.root, p)));
const base = (p) => p.slice(p.lastIndexOf("/") + 1);
const npmManifests = files.filter((p) => base(p) === "package.json");
const cargoManifests = files.filter((p) => base(p) === "Cargo.toml");
const pyManifests = files.filter((p) => /^requirements[^/]*\.txt$/.test(base(p)));
const lockfiles = new Set(files.filter((p) => ["bun.lock", "package-lock.json", "Cargo.lock"].includes(base(p))));
const binaryBunLocks = files.filter((p) => base(p) === "bun.lockb");
progress(`${npmManifests.length + cargoManifests.length + pyManifests.length} manifests, ${lockfiles.size} lockfiles under ${opts.root}`);

function nearestLock(manifest, names) {
  let dir = manifest.includes("/") ? dirname(manifest) : ".";
  for (;;) {
    for (const name of names) {
      const candidate = dir === "." ? name : `${dir}/${name}`;
      if (lockfiles.has(candidate)) return candidate;
    }
    if (dir === "." || dir === "/" || dir === "") return null;
    dir = dirname(dir);
  }
}

const read = (rel) => readFileSync(join(opts.root, rel), "utf8");

/* ------------------------------------------------------------------ */
/*  Lockfile parsers                                                   */
/* ------------------------------------------------------------------ */

const lockCache = new Map();

function parseBunLock(text) {
  // bun.lock is JSON with trailing commas.
  const json = JSON.parse(text.replace(/,(\s*[}\]])/g, "$1"));
  const byKey = new Map();
  for (const [key, value] of Object.entries(json.packages ?? {})) {
    const spec = Array.isArray(value) ? value[0] : null;
    if (typeof spec !== "string") continue;
    const at = spec.indexOf("@", 1);
    if (at < 0) continue;
    const name = spec.slice(0, at);
    const version = spec.slice(at + 1);
    if (!/^\d+\.\d+\.\d+/.test(version)) continue; // workspace:, git, file: …
    byKey.set(key, { name, version });
  }
  return { kind: "bun", byKey };
}

function parsePackageLock(text) {
  const json = JSON.parse(text);
  const byKey = new Map();
  if (json.packages) {
    for (const [key, info] of Object.entries(json.packages)) {
      const idx = key.lastIndexOf("node_modules/");
      if (idx < 0 || info.link || !/^\d+\.\d+\.\d+/.test(info.version ?? "")) continue;
      byKey.set(key, { name: info.name ?? key.slice(idx + "node_modules/".length), version: info.version });
    }
  } else {
    const walk = (deps, prefix) => {
      for (const [name, info] of Object.entries(deps ?? {})) {
        const key = `${prefix}node_modules/${name}`;
        if (/^\d+\.\d+\.\d+/.test(info.version ?? "")) byKey.set(key, { name, version: info.version });
        walk(info.dependencies, `${key}/`);
      }
    };
    walk(json.dependencies, "");
  }
  return { kind: "npm", byKey };
}

function parseCargoLock(text) {
  const packages = [];
  for (const block of text.split(/\r?\n\[\[package\]\]\r?\n/).slice(1)) {
    const name = block.match(/^name = "([^"]+)"/m)?.[1];
    const version = block.match(/^version = "([^"]+)"/m)?.[1];
    const source = block.match(/^source = "([^"]+)"/m)?.[1] ?? null;
    if (name && version) packages.push({ name, version, registry: /^(registry|sparse)\+/.test(source ?? "") });
  }
  return { kind: "cargo", packages };
}

function loadLock(rel) {
  if (!lockCache.has(rel)) {
    const text = read(rel);
    const name = base(rel);
    lockCache.set(rel, name === "bun.lock" ? parseBunLock(text) : name === "package-lock.json" ? parsePackageLock(text) : parseCargoLock(text));
  }
  return lockCache.get(rel);
}

/* ------------------------------------------------------------------ */
/*  Manifest parsers → direct dependencies                             */
/* ------------------------------------------------------------------ */

const direct = []; // { ecosystem, manifest, lockfile, name, kind, req, locked, exact }
const manifestNotes = [];

const NPM_SECTIONS = { dependencies: "prod", devDependencies: "dev", optionalDependencies: "optional" };
for (const manifest of npmManifests) {
  let pkg;
  try { pkg = JSON.parse(read(manifest)); } catch { manifestNotes.push(`${manifest}: unreadable JSON`); continue; }
  const lockfile = nearestLock(manifest, ["bun.lock", "package-lock.json"]);
  const lock = lockfile ? loadLock(lockfile) : null;
  const lockDir = lockfile && lockfile.includes("/") ? dirname(lockfile) : ".";
  const manifestDir = manifest.includes("/") ? dirname(manifest) : ".";
  const wsPath = manifestDir === lockDir ? "" : manifestDir.slice(lockDir === "." ? 0 : lockDir.length + 1);
  for (const [section, kind] of Object.entries(NPM_SECTIONS)) {
    for (const [alias, spec] of Object.entries(pkg[section] ?? {})) {
      if (typeof spec !== "string") continue;
      let name = alias;
      let req = spec;
      const npmAlias = spec.match(/^npm:((?:@[^/]+\/)?[^@]+)@(.+)$/);
      if (npmAlias) { name = npmAlias[1]; req = npmAlias[2]; }
      else if (/^(workspace|file|link|portal|git|github|https?):|^git\+|\//.test(spec)) continue;
      let locked = null;
      if (lock?.kind === "bun") {
        locked = (pkg.name && lock.byKey.get(`${pkg.name}/${alias}`)) || lock.byKey.get(alias) || null;
      } else if (lock?.kind === "npm") {
        locked = (wsPath && lock.byKey.get(`${wsPath}/node_modules/${alias}`)) || lock.byKey.get(`node_modules/${alias}`) || null;
      }
      if (locked?.name) name = locked.name;
      direct.push({ ecosystem: "npm", manifest, lockfile, name, kind, req, locked: locked?.version ?? null, exact: /^=?\d+\.\d+\.\d+(-[\w.]+)?$/.test(req) });
    }
  }
  for (const key of ["overrides", "resolutions", "patchedDependencies"]) {
    const entries = Object.entries(pkg[key] ?? {});
    if (entries.length) manifestNotes.push(`${manifest} ${key}: ${entries.map(([k, v]) => `${k} → ${typeof v === "string" ? v : JSON.stringify(v)}`).join("; ")}`);
  }
}

function parseCargoToml(text) {
  const deps = [];
  let section = null;
  let table = null;
  const SECTION = /^(?:target\..+\.|workspace\.)?(dependencies|dev-dependencies|build-dependencies)$/;
  const SUBTABLE = /^(?:target\..+\.|workspace\.)?(dependencies|dev-dependencies|build-dependencies)\.([A-Za-z0-9_-]+)$/;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.replace(/\s+#.*$/, "").trim();
    if (!line || line.startsWith("#")) continue;
    const header = line.match(/^\[([^\[\]]+)\]$/);
    if (header) {
      const h = header[1].trim();
      const sub = h.match(SUBTABLE);
      const sec = h.match(SECTION);
      section = sec ? sec[1] : null;
      table = null;
      if (sub) {
        table = { name: sub[2], kind: sub[1], req: null, local: false };
        deps.push(table);
      }
      continue;
    }
    if (line.startsWith("[")) { section = null; table = null; continue; }
    if (table) {
      const version = line.match(/^version\s*=\s*"([^"]+)"/);
      if (version) table.req = version[1];
      if (/^(path|git)\s*=/.test(line)) table.local = true;
      const pkgName = line.match(/^package\s*=\s*"([^"]+)"/);
      if (pkgName) table.name = pkgName[1];
      continue;
    }
    if (!section) continue;
    if (/^[A-Za-z0-9_-]+\.workspace\s*=\s*true/.test(line)) continue; // inherited from [workspace.dependencies]
    const kv = line.match(/^([A-Za-z0-9_-]+)\s*=\s*(.+)$/);
    if (!kv) continue;
    const [, key, value] = kv;
    if (value.startsWith('"')) {
      deps.push({ name: key, kind: section, req: value.match(/^"([^"]*)"/)?.[1] ?? null, local: false });
    } else if (value.startsWith("{")) {
      if (/\bworkspace\s*=\s*true/.test(value)) continue;
      deps.push({
        name: value.match(/\bpackage\s*=\s*"([^"]+)"/)?.[1] ?? key,
        kind: section,
        req: value.match(/\bversion\s*=\s*"([^"]+)"/)?.[1] ?? null,
        local: /\b(path|git)\s*=/.test(value),
      });
    }
  }
  return deps;
}

function pickCargoLocked(packages, name, req) {
  const candidates = packages.filter((p) => p.name === name && p.registry);
  if (!candidates.length) return null;
  const sorted = candidates.sort((a, b) => compareVersions(parseVersion(b.version), parseVersion(a.version)));
  const exact = req?.match(/^=\s*(\S+)$/)?.[1];
  if (exact) return sorted.find((p) => p.version === exact)?.version ?? sorted[0].version;
  const wanted = parseVersion(req?.replace(/^[\^~>=<\s]+/, ""));
  if (!wanted) return sorted[0].version;
  return sorted.find((p) => compatLine(parseVersion(p.version)) === compatLine(wanted))?.version ?? sorted[0].version;
}

const CARGO_KIND = { dependencies: "prod", "dev-dependencies": "dev", "build-dependencies": "build" };
for (const manifest of cargoManifests) {
  const lockfile = nearestLock(manifest, ["Cargo.lock"]);
  const lock = lockfile ? loadLock(lockfile) : null;
  for (const dep of parseCargoToml(read(manifest))) {
    if (dep.local && !dep.req) continue;
    direct.push({
      ecosystem: "crates.io", manifest, lockfile, name: dep.name, kind: CARGO_KIND[dep.kind],
      req: dep.req, locked: lock ? pickCargoLocked(lock.packages, dep.name, dep.req) : null, exact: /^=/.test(dep.req ?? ""),
    });
  }
}

for (const manifest of pyManifests) {
  for (const raw of read(manifest).split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, "").trim();
    if (!line || line.startsWith("-")) continue;
    const m = line.match(/^([A-Za-z0-9_.-]+)(?:\[[^\]]*\])?\s*(?:(==|>=|<=|~=|!=|>|<)\s*([^\s;,]+))?/);
    if (!m) continue;
    direct.push({ ecosystem: "PyPI", manifest, lockfile: null, name: m[1], kind: "prod", req: m[2] ? `${m[2]}${m[3]}` : "(unpinned)", locked: m[2] === "==" ? m[3] : null, exact: m[2] === "==" });
  }
}

/* ------------------------------------------------------------------ */
/*  Registry signals for direct dependencies                           */
/* ------------------------------------------------------------------ */

const encodeNpm = (name) => encodeURIComponent(name).replace(/^%40/, "@");

async function npmSignals(name, lockedVersions) {
  const doc = await fetchJson(`https://registry.npmjs.org/${encodeNpm(name)}`, {
    headers: { accept: "application/vnd.npm.install-v1+json; q=1.0, application/json; q=0.8" },
  }, { timeoutMs: 60000 });
  if (!doc) return { error: "not found" };
  const latest = doc["dist-tags"]?.latest ?? null;
  const deprecated = {};
  for (const v of [latest, ...lockedVersions]) {
    const msg = v && doc.versions?.[v]?.deprecated;
    if (msg) deprecated[v] = msg;
  }
  return { latest, lastActivity: doc.modified ?? null, deprecated };
}

let lastCratesCall = 0;
async function cratesSignals(name, lockedVersions) {
  const wait = lastCratesCall + 1100 - Date.now(); // crates.io crawler policy: at most 1 request/second
  if (wait > 0) await sleep(wait);
  lastCratesCall = Date.now();
  const doc = await fetchJson(`https://crates.io/api/v1/crates/${encodeURIComponent(name)}`);
  if (!doc?.crate) return { error: "not found" };
  const versions = doc.versions ?? [];
  const live = versions.filter((v) => !v.yanked);
  const newest = live.map((v) => v.created_at).filter(Boolean).sort().at(-1) ?? doc.crate.updated_at ?? null;
  const latest = doc.crate.max_stable_version ?? doc.crate.newest_version ?? doc.crate.max_version ?? null;
  const deprecated = {};
  if (/\+deprecated|deprecated|unmaintained|no longer maintained/i.test(`${latest ?? ""} ${doc.crate.description ?? ""}`)) {
    deprecated[latest ?? "latest"] = `crate metadata: ${latest ?? ""} — ${doc.crate.description ?? ""}`.trim();
  }
  const yanked = lockedVersions.filter((v) => versions.some((entry) => entry.num === v && entry.yanked));
  return { latest, lastActivity: newest, deprecated, yanked, repository: doc.crate.repository ?? null };
}

async function pypiSignals(name, lockedVersions) {
  const doc = await fetchJson(`https://pypi.org/pypi/${encodeURIComponent(name)}/json`);
  if (!doc?.info) return { error: "not found" };
  const latest = doc.info.version ?? null;
  const uploads = (doc.releases?.[latest] ?? []).map((f) => f.upload_time_iso_8601).filter(Boolean).sort();
  const deprecated = {};
  if ((doc.info.classifiers ?? []).some((c) => /Development Status :: 7 - Inactive/.test(c))) deprecated[latest] = "PyPI classifier: Inactive";
  const yanked = lockedVersions.filter((v) => (doc.releases?.[v] ?? []).some((f) => f.yanked));
  return { latest, lastActivity: uploads.at(-1) ?? null, deprecated, yanked };
}

const signals = new Map(); // `${ecosystem}|${name}` → signals
if (!opts.skipSignals) {
  const groups = new Map();
  for (const dep of direct) {
    const key = `${dep.ecosystem}|${dep.name}`;
    if (!groups.has(key)) groups.set(key, { ecosystem: dep.ecosystem, name: dep.name, locked: new Set() });
    if (dep.locked) groups.get(key).locked.add(dep.locked);
  }
  const entries = [...groups.values()];
  let done = 0;
  progress(`registry signals for ${entries.length} packages (crates.io is paced at 1 request/second)`);
  const run = async (group) => {
    if (++done % 25 === 0) progress(`registry signals ${done}/${entries.length}`);
    try {
      const locked = [...group.locked];
      const result = group.ecosystem === "npm" ? await npmSignals(group.name, locked)
        : group.ecosystem === "crates.io" ? await cratesSignals(group.name, locked)
          : await pypiSignals(group.name, locked);
      signals.set(`${group.ecosystem}|${group.name}`, result);
    } catch (error) {
      signals.set(`${group.ecosystem}|${group.name}`, { error: String(error?.message ?? error) });
    }
  };
  await Promise.all([
    mapLimit(entries.filter((g) => g.ecosystem !== "crates.io"), 8, run),
    mapLimit(entries.filter((g) => g.ecosystem === "crates.io"), 1, run),
  ]);
}

/* ------------------------------------------------------------------ */
/*  OSV advisories for every locked package                            */
/* ------------------------------------------------------------------ */

const CVSS3 = {
  AV: { N: 0.85, A: 0.62, L: 0.55, P: 0.2 }, AC: { L: 0.77, H: 0.44 }, UI: { N: 0.85, R: 0.62 },
  CIA: { H: 0.56, L: 0.22, N: 0 },
};

function cvss3Score(vector) {
  const m = Object.fromEntries(String(vector).split("/").slice(1).map((part) => part.split(":")));
  if (!m.AV || !m.AC || !m.PR || !m.UI || !m.S || !m.C || !m.I || !m.A) return null;
  const changed = m.S === "C";
  const pr = { N: 0.85, L: changed ? 0.68 : 0.62, H: changed ? 0.5 : 0.27 }[m.PR];
  const iss = 1 - (1 - CVSS3.CIA[m.C]) * (1 - CVSS3.CIA[m.I]) * (1 - CVSS3.CIA[m.A]);
  const impact = changed ? 7.52 * (iss - 0.029) - 3.25 * Math.pow(iss - 0.02, 15) : 6.42 * iss;
  const exploitability = 8.22 * CVSS3.AV[m.AV] * CVSS3.AC[m.AC] * pr * CVSS3.UI[m.UI];
  if (impact <= 0) return 0;
  const raw = changed ? Math.min(1.08 * (impact + exploitability), 10) : Math.min(impact + exploitability, 10);
  return Math.ceil(raw * 10) / 10;
}

/** OSV keeps RustSec metadata (cvss, informational, affected functions) per affected package. */
function affectedEntries(vuln, ecosystem, name) {
  return (vuln.affected ?? []).filter((a) => a.package?.ecosystem === ecosystem && a.package?.name === name);
}

function severityOf(vuln, entries) {
  const ds = vuln.database_specific ?? {};
  if (typeof ds.severity === "string") return ds.severity.toLowerCase();
  const vectors = [
    ...(vuln.severity ?? []).filter((s) => s.type === "CVSS_V3").map((s) => s.score),
    ...entries.map((a) => a.database_specific?.cvss).filter((v) => typeof v === "string" && v.startsWith("CVSS:3")),
  ];
  for (const vector of vectors) {
    const score = cvss3Score(vector);
    if (score === null) continue;
    return score >= 9 ? "critical" : score >= 7 ? "high" : score >= 4 ? "moderate" : score > 0 ? "low" : "unrated";
  }
  return "unrated"; // RustSec often publishes without a CVSS vector; read these rather than skipping them
}

function fixedVersions(vuln, ecosystem, name, current) {
  const fixed = new Set();
  for (const affected of affectedEntries(vuln, ecosystem, name)) {
    for (const range of affected.ranges ?? []) for (const event of range.events ?? []) if (event.fixed) fixed.add(event.fixed);
  }
  const cur = parseVersion(current);
  return [...fixed]
    .filter((v) => !cur || !parseVersion(v) || compareVersions(parseVersion(v), cur) > 0)
    .sort((a, b) => compareVersions(parseVersion(a) ?? { major: 0, minor: 0, patch: 0 }, parseVersion(b) ?? { major: 0, minor: 0, patch: 0 }));
}

const advisories = [];
const informational = [];
let osvError = null;
if (!opts.skipOsv) {
  const locked = new Map(); // `${eco}|${name}|${version}` → { ecosystem, name, version, lockfiles:Set }
  const add = (ecosystem, name, version, lockfile) => {
    const key = `${ecosystem}|${name}|${version}`;
    if (!locked.has(key)) locked.set(key, { ecosystem, name, version, lockfiles: new Set() });
    locked.get(key).lockfiles.add(lockfile);
  };
  for (const rel of lockfiles) {
    const lock = loadLock(rel);
    if (lock.kind === "cargo") { for (const p of lock.packages) if (p.registry) add("crates.io", p.name, p.version, rel); }
    else for (const p of lock.byKey.values()) add("npm", p.name, p.version, rel);
  }
  for (const dep of direct) if (dep.ecosystem === "PyPI" && dep.locked) add("PyPI", dep.name, dep.locked, dep.manifest);
  const queries = [...locked.values()];
  progress(`OSV query for ${queries.length} locked package versions`);
  try {
    const hits = [];
    for (let i = 0; i < queries.length; i += 1000) {
      let pending = queries.slice(i, i + 1000).map((query) => ({ query, ids: new Set(), pageToken: undefined }));
      while (pending.length) {
        const body = JSON.stringify({ queries: pending.map(({ query, pageToken }) => ({
          package: { name: query.name, ecosystem: query.ecosystem }, version: query.version, page_token: pageToken,
        })) });
        const res = await fetchJson("https://api.osv.dev/v1/querybatch", { method: "POST", body, headers: { "content-type": "application/json" } }, { timeoutMs: 60000 });
        if (res?.results?.length !== pending.length) throw new Error("OSV returned an incomplete batch");
        pending = pending.filter((entry, index) => {
          const result = res.results[index];
          for (const vuln of result.vulns ?? []) entry.ids.add(vuln.id);
          const nextToken = result.next_page_token;
          if (nextToken && nextToken === entry.pageToken) throw new Error("OSV repeated a page token");
          entry.pageToken = nextToken;
          if (!nextToken && entry.ids.size) hits.push({ query: entry.query, ids: [...entry.ids] });
          return Boolean(nextToken);
        });
      }
    }
    const ids = [...new Set(hits.flatMap((h) => h.ids))];
    progress(`OSV details for ${ids.length} advisories`);
    const details = new Map();
    await mapLimit(ids, 8, async (id) => {
      try { details.set(id, await fetchJson(`https://api.osv.dev/v1/vulns/${encodeURIComponent(id)}`)); }
      catch (error) { details.set(id, { id, summary: `(details unavailable: ${error.message})` }); }
    });
    for (const { query, ids: hitIds } of hits) {
      const seen = new Set();
      const ordered = hitIds.map((id) => details.get(id)).filter((v) => v && !v.withdrawn)
        .sort((a, b) => (/^(RUSTSEC|GHSA)/.test(b.id) ? 1 : 0) - (/^(RUSTSEC|GHSA)/.test(a.id) ? 1 : 0));
      for (const vuln of ordered) {
        if (seen.has(vuln.id)) continue;
        [vuln.id, ...(vuln.aliases ?? [])].forEach((id) => seen.add(id));
        const entries = affectedEntries(vuln, query.ecosystem, query.name);
        const info = vuln.database_specific?.informational ?? entries.map((a) => a.database_specific?.informational).find(Boolean) ?? null;
        const functions = entries.flatMap((a) => a.ecosystem_specific?.affects?.functions ?? a.ecosystem_specific?.affected_functions ?? []).filter(Boolean);
        const row = {
          ecosystem: query.ecosystem, name: query.name, version: query.version, lockfiles: [...query.lockfiles],
          id: vuln.id, aliases: (vuln.aliases ?? []).filter((a) => /^(CVE|GHSA|RUSTSEC)-/.test(a)),
          severity: info ? "info" : severityOf(vuln, entries), informational: info,
          summary: vuln.summary ?? (vuln.details ?? "").split("\n")[0], fixed: fixedVersions(vuln, query.ecosystem, query.name, query.version),
          functions: [...new Set(functions)],
        };
        (info ? informational : advisories).push(row);
      }
    }
    advisories.sort((a, b) => (SEVERITY_RANK[b.severity] ?? 0) - (SEVERITY_RANK[a.severity] ?? 0) || a.name.localeCompare(b.name));
  } catch (error) {
    osvError = String(error?.message ?? error);
  }
}

/* ------------------------------------------------------------------ */
/*  Assemble rows and write the report                                 */
/* ------------------------------------------------------------------ */

const vulnerableKeys = new Set(advisories.map((a) => `${a.ecosystem}|${a.name}|${a.version}`));
const rows = direct.map((dep) => {
  const s = signals.get(`${dep.ecosystem}|${dep.name}`) ?? {};
  const age = daysSince(s.lastActivity);
  const flags = [];
  const depMsg = (dep.locked && s.deprecated?.[dep.locked]) || (s.latest && s.deprecated?.[s.latest]);
  if (depMsg) flags.push(`deprecated: ${depMsg}`);
  if (dep.locked && s.yanked?.includes(dep.locked)) flags.push("locked version yanked");
  if (age !== null && age > opts.staleDays) flags.push(`no release in ${Math.round(age / 365 * 10) / 10}y`);
  if (dep.locked && vulnerableKeys.has(`${dep.ecosystem}|${dep.name}|${dep.locked}`)) flags.push("advisory at locked version");
  if (dep.exact) flags.push("exact pin");
  if (!dep.locked && dep.ecosystem !== "PyPI") flags.push("not in lockfile");
  if (s.error) flags.push(`registry: ${s.error}`);
  return { ...dep, latest: s.latest ?? null, update: updateKind(dep.locked ?? dep.req?.replace(/^[\^~>=<\s]+/, ""), s.latest), lastActivity: s.lastActivity ?? null, flags };
});

const attention = rows.filter((r) => r.update === "breaking" || r.flags.some((f) => !/^(exact pin|not in lockfile)$/.test(f)));
const compatible = rows.filter((r) => r.update === "minor" || r.update === "patch");

mkdirSync(opts.out, { recursive: true });
writeFileSync(join(opts.out, "dep-scan.json"), JSON.stringify({ generatedAt: new Date().toISOString(), root: opts.root, lockfiles: [...lockfiles], manifestNotes, osvError, advisories, informational, direct: rows }, null, 2));

const md = [];
md.push(`# Dependency scan — ${today}`, "");
md.push(`Root: \`${opts.root}\``, "");
md.push(`- Manifests: ${npmManifests.length} package.json, ${cargoManifests.length} Cargo.toml, ${pyManifests.length} requirements*.txt`);
md.push(`- Lockfiles: ${[...lockfiles].map((l) => `\`${l}\``).join(", ") || "none"}`);
if (binaryBunLocks.length) md.push(`- Binary bun.lockb not parsed: ${binaryBunLocks.join(", ")} (run \`bun install --save-text-lockfile\`)`);
md.push(`- Direct dependency rows: ${rows.length} (${attention.length} need attention, ${compatible.length} have newer minor/patch candidates)`);
md.push(`- Advisories: ${advisories.length}${osvError ? ` (OSV error: ${osvError})` : ""}; informational notices: ${informational.length}`, "");

md.push("## Advisories at locked versions", "");
if (opts.skipOsv) md.push("Skipped (--skip-osv).", "");
else if (osvError) md.push("OSV results are incomplete. See the error above.", "");
else if (!advisories.length) md.push("None found.", "");
else {
  md.push("| Severity | Package | Ecosystem | Lockfiles | Advisory | Summary | Fixed in |", "| --- | --- | --- | --- | --- | --- | --- |");
  for (const a of advisories) {
    const fns = a.functions.length ? ` (affects ${a.functions.slice(0, 3).join(", ")}${a.functions.length > 3 ? ", …" : ""})` : "";
    md.push(`| ${a.severity} | ${cell(`${a.name}@${a.version}`)} | ${a.ecosystem} | ${cell(a.lockfiles.join(", "))} | ${cell([a.id, ...a.aliases.filter((x) => x !== a.id)].slice(0, 3).join(" "))} | ${cell(a.summary).slice(0, 160)}${cell(fns)} | ${cell(a.fixed.slice(0, 3).join(", ") || "no fix listed")} |`);
  }
  md.push("");
}

md.push("## Informational notices (unmaintained, unsound, notice)", "");
if (opts.skipOsv) md.push("Skipped (--skip-osv).", "");
else if (osvError) md.push("OSV results are incomplete. See the error above.", "");
else if (!informational.length) md.push("None found.", "");
else {
  md.push("| Kind | Package | Lockfiles | Advisory | Summary |", "| --- | --- | --- | --- | --- |");
  for (const a of informational) md.push(`| ${a.informational} | ${cell(`${a.name}@${a.version}`)} | ${cell(a.lockfiles.join(", "))} | ${a.id} | ${cell(a.summary).slice(0, 160)} |`);
  md.push("");
}

const table = (list) => {
  const out = ["| Manifest | Package | Kind | Requirement | Locked | Latest | Update | Last activity | Flags |", "| --- | --- | --- | --- | --- | --- | --- | --- | --- |"];
  for (const r of list) out.push(`| ${cell(r.manifest)} | ${cell(r.name)} | ${r.kind} | ${cell(r.req)} | ${cell(r.locked ?? "")} | ${cell(r.latest ?? "")} | ${r.update} | ${cell((r.lastActivity ?? "").slice(0, 10))} | ${cell(r.flags.join("; "))} |`);
  return out;
};
md.push("## Direct dependencies that need a decision", "", "Breaking update available, deprecated, yanked, stale, or vulnerable at the locked version.", "");
md.push(...(attention.length ? table(attention) : ["None."]), "");
md.push("## Minor and patch candidates", "", "Check each declared range, peer constraint and exact pin before choosing a lockfile refresh.", "");
md.push(...(compatible.length ? table(compatible) : ["None."]), "");
if (manifestNotes.length) {
  md.push("## Overrides, resolutions and patches to re-justify", "");
  for (const note of manifestNotes) md.push(`- ${cell(note)}`);
  md.push("");
}
md.push("## All direct dependencies", "");
md.push(...table(rows), "");
writeFileSync(join(opts.out, "dep-scan.md"), md.join("\n"));

const bySeverity = advisories.reduce((acc, a) => ({ ...acc, [a.severity]: (acc[a.severity] ?? 0) + 1 }), {});
console.log(`dep-scan: ${rows.length} direct dependency rows, ${attention.length} need attention, ${compatible.length} minor/patch candidates`);
console.log(`advisories: ${JSON.stringify(bySeverity)}; informational: ${informational.length}${osvError ? `; OSV error: ${osvError}` : ""}`);
console.log(`report: ${join(opts.out, "dep-scan.md")}`);
