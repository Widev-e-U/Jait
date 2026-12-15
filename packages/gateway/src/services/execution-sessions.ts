import type { FastifyInstance } from "fastify";

export const MAX_RESTART_ATTEMPTS = 3;
const RETRY_INTERVAL_MS = 15_000;

export interface InterruptedSession {
  id: string;
  attempts: number;
}

interface SessionRecovery<T extends InterruptedSession> {
  prepare?: () => void;
  pending: () => readonly T[];
  /** A streaming request can release its startup slot once the session owns a live turn. */
  recover: (session: T, exhausted: boolean, admitted?: () => void) => Promise<boolean>;
  maintain?: () => void;
  /** Retry this kind on the periodic sweep even without a reconcile hook, so a
   * recovery that declines once is retried instead of waiting for the next boot. */
  periodic?: boolean;
  concurrency: number;
}

/** Owns restart recovery for execution sessions. Each kind supplies its durable
 * state and re-enters its normal execution path with its own authority. */
export class ExecutionSessions {
  private readonly recovery = new Map<string, {
    prepare?: () => void;
    run: () => Promise<number>;
    maintain?: () => void;
    periodic?: boolean;
  }>();
  private closed = false;
  private startupTimer: NodeJS.Immediate | undefined;
  private retryInterval: NodeJS.Timeout | undefined;

  constructor(private readonly app: FastifyInstance, automatic: boolean) {
    if (automatic) {
      app.addHook("onReady", async () => {
        if (this.closed) return;
        for (const adapter of this.recovery.values()) adapter.prepare?.();
        this.startupTimer = setImmediate(() => this.sweep(false));
        if ([...this.recovery.values()].some((adapter) => adapter.maintain || adapter.periodic)) {
          this.retryInterval = setInterval(() => this.sweep(true), RETRY_INTERVAL_MS);
          this.retryInterval.unref();
        }
      });
    }
    app.addHook("preClose", async () => {
      this.beginShutdown();
    });
  }

  /** Synchronously freeze restart recovery and mark the gateway as shutting down. */
  beginShutdown(): void {
    this.closed = true;
    if (this.startupTimer) {
      clearImmediate(this.startupTimer);
      this.startupTimer = undefined;
    }
    if (this.retryInterval) {
      clearInterval(this.retryInterval);
      this.retryInterval = undefined;
    }
  }

  get isClosed(): boolean {
    return this.closed;
  }

  register<T extends InterruptedSession>(kind: "chat" | "thread", adapter: SessionRecovery<T>): () => Promise<number> {
    let running = false;
    const recover = async (session: T, admitted?: () => void): Promise<boolean> => {
      try {
        return await adapter.recover(session, session.attempts >= MAX_RESTART_ATTEMPTS, admitted);
      } catch (error) {
        this.app.log.error({ error, kind, sessionId: session.id }, "Session restart recovery failed");
        return false;
      }
    };
    const run = async (background = false): Promise<number> => {
      if (this.closed || running) return 0;
      running = true;
      try {
        const pending = adapter.pending();
        let next = 0;
        let recovered = 0;
        await Promise.all(Array.from({ length: Math.min(adapter.concurrency, pending.length) }, async () => {
          while (!this.closed && next < pending.length) {
            const session = pending[next++]!;
            // Automatic sweeps limit concurrent admissions. A recovered chat may
            // stream for hours, so keep observing its result without blocking the
            // queue. Explicit callers still wait for the full recovery result.
            const started = background
              ? await new Promise<boolean>(resolve => {
                  void recover(session, () => resolve(true)).then(resolve);
                })
              : await recover(session);
            if (started) recovered++;
          }
        }));
        return recovered;
      } finally {
        running = false;
      }
    };
    this.recovery.set(kind, { prepare: adapter.prepare, maintain: adapter.maintain, periodic: adapter.periodic, run: () => run(true) });
    return run;
  }

  private sweep(periodic: boolean): void {
    if (this.closed) return;
    for (const [kind, { run, maintain, periodic: retry }] of this.recovery) {
      if (periodic && !maintain && !retry) continue;
      void run().catch((error) => this.app.log.error({ error, kind }, "Session recovery scan failed"));
      if (periodic) {
        try {
          maintain?.();
        } catch (error) {
          this.app.log.error({ error, kind }, "Session reconciliation failed");
        }
      }
    }
  }
}

const lifecycles = new WeakMap<FastifyInstance, ExecutionSessions>();

export function executionSessionsFor(app: FastifyInstance, automatic: boolean): ExecutionSessions {
  let sessions = lifecycles.get(app);
  if (!sessions) {
    sessions = new ExecutionSessions(app, automatic);
    lifecycles.set(app, sessions);
  }
  return sessions;
}
