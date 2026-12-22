import type { AppConfig } from "../config.js";
import type { UserService } from "./users.js";
import type { AgentSources } from "./agent-sources.js";
import { instruction, prompt, type Work } from "./agent-work.js";
import { callJaitLlmCompletion, resolveJaitLlmConfig } from "./jait-llm.js";

export function privateCompletion(config: AppConfig, users: UserService) {
  return async (work: Pick<Work, "user" | "thread" | "model">, policy: string, input: string, signal: AbortSignal) => {
    const { apiKeys, jaitBackend } = users.getSettings(work.user);
    const llm = resolveJaitLlmConfig({ config, apiKeys, jaitBackend, requestedModel: work.model ?? undefined, strictModel: true });
    return callJaitLlmCompletion(llm, [{ role: "system", content: policy }, { role: "user", content: input }],
      { sessionId: work.thread, signal, maxTokens: 3000, temperature: 0, requireComplete: true });
  };
}

// A model sees a bounded snapshot only. It never gets a tool registry, process,
// project root, provider session, or access to the connector credentials.
export class AgentRunner {
  private timer?: ReturnType<typeof setInterval>;
  private active = new Map<string, AbortController>();
  private closed = false;
  private cleanupAt = 0;
  constructor(readonly sources: AgentSources, readonly complete: ReturnType<typeof privateCompletion>,
    readonly onError: () => void) {}

  start() {
    const tick = () => {
      void this.sources.sync().catch(this.onError);
      void this.drain().catch(this.onError);
    };
    this.timer = setInterval(tick, 2000);
    this.timer.unref();
    tick();
  }

  close() {
    this.closed = true;
    clearInterval(this.timer);
    this.sources.close();
    for (const controller of this.active.values()) controller.abort();
  }

  async drain() {
    const store = this.sources.store;
    const now = store.clock();
    if (!this.closed && this.cleanupAt <= now) {
      this.cleanupAt = now + 3600000;
      store.sql("cleanup").run(now - 30 * 86400000);
      store.sql("cleanupUsage").run(Math.floor(now / 86400000) - 30);
    }
    const tasks = [];
    while (!this.closed && this.active.size < 4) {
      const work = store.claim(this.sources.available());
      if (!work) break;
      tasks.push(this.execute(work));
    }
    await Promise.all(tasks);
  }

  private async execute(work: Work) {
    const store = this.sources.store;
    const controller = new AbortController();
    this.active.set(work.id, controller);
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(90000)]);
    const valid = () => !signal.aborted && store.current(work) && this.sources.allowed(work.user, work.rule);
    const watch = setInterval(() => {
      try { if (!valid()) controller.abort(); } catch { controller.abort(); }
    }, 500);
    try {
      const evidence = this.sources.evidence(work);
      const answer = await this.complete(work, instruction, prompt(work, evidence), signal);
      if (valid() && evidence === this.sources.evidence(work) && store.finish(work, answer)) return;
    } catch {
      // Model and connector exceptions can include private content.
    } finally {
      clearInterval(watch);
      this.active.delete(work.id);
    }
    if (!this.closed) store.fail(work);
  }
}
