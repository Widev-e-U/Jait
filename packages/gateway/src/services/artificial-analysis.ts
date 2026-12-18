import { createHash } from "node:crypto";

interface Benchmark { intelligence: number; costPerTask?: number }
type Index = Map<string, Benchmark | null>;
interface Page {
  pagination: { has_more: boolean };
  intelligence_index_version: number;
  data: Array<{
    name: string;
    slug: string;
    evaluations?: { artificial_analysis_intelligence_index?: number };
    artificial_analysis_intelligence_index_cost?: { cost_per_task?: { total_cost?: number } };
  }>;
}

// Keep size, version and reasoning suffixes. A fuzzy match can assign a cheap
// model the benchmark of a much larger sibling.
function alias(name: string) {
  return name.toLowerCase().replace(/[\s._-]+/g, "-").trim();
}

export function benchmarkFor(index: Index, id: string, name: string) {
  const leaf = id.split("/").at(-1)!;
  return index.get(alias(leaf)) ?? index.get(alias(name)) ?? index.get(alias(leaf.replace(/-\d{4}-\d{2}-\d{2}$/, "")));
}

async function download(key: string) {
  const signal = AbortSignal.timeout(8000);
  const index: Index = new Map();
  let version: number | undefined;
  for (let page = 1; page <= 50; page++) {
    const response = await fetch(`https://artificialanalysis.ai/api/v2/language/models/free?page=${page}`, {
      headers: { "x-api-key": key }, signal, redirect: "error",
    });
    if (!response.ok) throw new Error("Benchmark request failed");
    const body = await response.json() as Page;
    version ??= body.intelligence_index_version;
    if (version !== body.intelligence_index_version) throw new Error("Index changed during refresh");
    for (const row of body.data) {
      const intelligence = row.evaluations?.artificial_analysis_intelligence_index;
      if (typeof intelligence !== "number" || !Number.isFinite(intelligence)) continue;
      const cost = row.artificial_analysis_intelligence_index_cost?.cost_per_task?.total_cost;
      const benchmark: Benchmark = { intelligence };
      if (typeof cost === "number" && Number.isFinite(cost) && cost >= 0) benchmark.costPerTask = cost;
      for (const id of new Set([alias(row.slug), alias(row.name)])) {
        index.set(id, index.has(id) ? null : benchmark);
      }
    }
    if (body.pagination.has_more === false && index.size) return index;
  }
  throw new Error("Incomplete benchmark catalog");
}

const day = 86_400_000;
interface Snapshot { index: Index; updated?: number; retry: number; pending?: Promise<Index> }
const snapshots = new Map<string, Snapshot>();

// Coalesce concurrent agents. Never cache keys, task text or provider lists.
export async function benchmarks(key?: string, now = Date.now(), background = false): Promise<Index> {
  if (!key?.trim()) return new Map();
  const hash = createHash("sha256").update(key).digest("hex");
  const snapshot: Snapshot = snapshots.get(hash) ?? { index: new Map(), retry: 0 };
  const hasUsableSnapshot = snapshot.updated !== undefined && now - snapshot.updated < 7 * day;
  const usable = () => hasUsableSnapshot ? snapshot.index : new Map();
  if (now < snapshot.retry) return usable();
  if (snapshot.pending) return background ? usable() : snapshot.pending;
  if (snapshots.size >= 64 && !snapshots.has(hash)) snapshots.delete(snapshots.keys().next().value!);
  snapshots.set(hash, snapshot);
  snapshot.pending = download(key.trim()).then(index => {
    snapshot.index = index;
    snapshot.updated = now;
    snapshot.retry = now + day;
    return index;
  }).catch(() => {
    snapshot.retry = now + 300_000;
    return usable();
  }).finally(() => { delete snapshot.pending; });
  return background ? usable() : snapshot.pending;
}
