import { Worker } from "node:worker_threads";
import { loadDatabaseRetentionPolicy } from "./database-retention.js";

export function scheduleDatabaseRetention(
  dbPath: string,
  policy = loadDatabaseRetentionPolicy(),
): () => void {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let worker: Worker | undefined;

  const schedule = (delayMs: number) => {
    timer = setTimeout(() => {
      try {
        const extension = import.meta.url.endsWith(".ts") ? "ts" : "js";
        const run = new Worker(new URL(`./database-retention-worker.${extension}`, import.meta.url), {
          workerData: { dbPath, policy },
        });
        worker = run;
        const finish = () => {
          if (worker !== run) return;
          worker = undefined;
          if (!stopped) schedule(policy.intervalMs);
        };
        // Bun does not emit a Worker exit event on every normal completion.
        run.once("message", () => {
          finish();
          void Promise.resolve(run.terminate())
            .catch(error => console.error("[retention] Worker teardown failed:", error));
        });
        run.on("error", (error) => {
          console.error("[retention] Run failed:", error);
          finish();
        });
        run.once("exit", (code) => {
          if (worker !== run || stopped) return;
          if (code !== 0) console.warn(`[retention] Worker exited with code ${code}.`);
          finish();
        });
        run.unref();
      } catch (error) {
        console.error("[retention] Could not start worker:", error);
        schedule(policy.intervalMs);
      }
    }, delayMs);
    timer.unref();
  };

  if ((policy.enabled || policy.searchIndexCleanupEnabled) && dbPath !== ":memory:") {
    schedule(policy.initialDelayMs);
    console.log("[retention] Scheduled database retention.");
  }
  return () => {
    stopped = true;
    clearTimeout(timer);
    worker?.postMessage("stop");
  };
}
