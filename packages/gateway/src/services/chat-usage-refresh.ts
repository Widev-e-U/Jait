import { setImmediate } from "node:timers/promises";
import type { UsageSummary } from "@jait/shared";
import type { SqliteDatabase } from "../db/connection.js";

type Metrics = Partial<UsageSummary> | null;
interface Snapshot {
  provider?: string;
  model?: string;
  usageSummary?: Metrics;
  rounds?: Array<{ metrics?: Metrics }>;
}

function summarize(json: string) {
  // Invalid legacy JSON or a value that cannot be coerced to a number must
  // never block the import cursor or the pending queue.
  try {
    return summarizeFlow(JSON.parse(json));
  } catch (error) {
    if (!(error instanceof SyntaxError || error instanceof TypeError || error instanceof RangeError)) throw error;
  }
}

function summarizeFlow(flow: Snapshot) {
  const recorded = (flow?.usageSummary?.totalTokens ?? 0) > 0 ? [flow.usageSummary]
    : Array.isArray(flow?.rounds) ? flow.rounds.flatMap(round =>
      round && typeof round === "object" && !Array.isArray(round) ? [round.metrics] : []) : [];
  let reported = 0;
  let estimated = 0;
  let amount = 0;
  const currency = recorded[0]?.cost?.currency;
  let priced = typeof currency === "string" && /^[A-Z]{3}$/.test(currency);
  for (const usage of recorded) {
    const tokens = usage?.totalTokens ?? (Number(usage?.promptTokens) + Number(usage?.completionTokens));
    if (!Number.isSafeInteger(tokens) || tokens <= 0) {
      priced = false;
      continue;
    }
    if (usage?.tokenUsageEstimated) estimated += tokens;
    else reported += tokens;
    const cost = usage?.cost;
    if (!cost || cost.basis !== "configured-rates" || cost.currency !== currency
      || !Number.isFinite(cost.amount) || cost.amount < 0) priced = false;
    else amount += cost.amount;
  }
  if (!reported && !estimated) return;
  const label = (value: unknown) => typeof value === "string" && value.trim() ? value.trim() : "Unknown";
  return [label(flow.provider), label(flow.model), reported, estimated, priced ? currency : null, priced ? amount : null];
}

// A transaction covers the source read, derived counters and queue acknowledgement.
// Yield between batches so even the initial import leaves room for interactive work.
export async function refreshChatUsage(sqlite: SqliteDatabase, signal?: AbortSignal) {
  const state = sqlite.prepare("SELECT before_id, refreshed_at FROM chat_usage_refresh WHERE id = 1");
  const first = sqlite.prepare("SELECT id FROM messages ORDER BY id DESC LIMIT 32");
  const older = sqlite.prepare("SELECT id FROM messages WHERE id < ? ORDER BY id DESC LIMIT 32");
  const pending = sqlite.prepare("SELECT message_id AS id FROM chat_usage_pending LIMIT 32");
  const lookup = sqlite.prepare(`SELECT session_id, created_at, context_flow FROM messages
    WHERE id = ? AND role = 'assistant' AND context_flow IS NOT NULL`);
  const save = sqlite.prepare(`INSERT OR REPLACE INTO chat_usage
    (message_id, session_id, created_at, provider, model, reported, estimated, currency, amount)
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`);
  const acknowledge = sqlite.prepare("DELETE FROM chat_usage_pending WHERE message_id = ?");
  const advance = sqlite.prepare("UPDATE chat_usage_refresh SET before_id = ? WHERE id = 1");
  const batch = sqlite.transaction(() => {
    const { before_id, refreshed_at } = state.get() as { before_id: string | null; refreshed_at: string | null };
    // Walk the primary key once. Triggers catch new and edited messages on either side of the cursor.
    const history = refreshed_at ? [] : before_id === null ? first.all() : older.all(before_id);
    const ids = (history.length ? history : pending.all()) as { id: string }[];
    if (!ids.length) {
      sqlite.prepare("UPDATE chat_usage_refresh SET refreshed_at = ?, before_id = NULL WHERE id = 1").run(new Date().toISOString());
      return false;
    }
    const deadline = performance.now() + 8;
    let lastId: string | undefined;
    for (const { id } of ids) {
      const row = lookup.get(id) as { session_id: string; created_at: string; context_flow: string } | undefined;
      const usage = row && summarize(row.context_flow);
      if (row && usage) save.run(id, row.session_id, row.created_at, ...usage);
      acknowledge.run(id);
      lastId = id;
      if (performance.now() >= deadline) break;
    }
    if (history.length) advance.run(lastId);
    return true;
  });
  while (!signal?.aborted && batch.immediate()) await setImmediate();
}

export function startChatUsageRefresh(sqlite: SqliteDatabase, onError: (error: unknown) => void) {
  const controller = new AbortController();
  let running: Promise<void> | undefined;
  const tick = () => {
    running ??= refreshChatUsage(sqlite, controller.signal).catch(onError).finally(() => { running = undefined; });
  };
  const timer = setInterval(tick, 15 * 60_000);
  timer.unref();
  tick();
  return async () => {
    clearInterval(timer);
    controller.abort();
    await running;
  };
}
