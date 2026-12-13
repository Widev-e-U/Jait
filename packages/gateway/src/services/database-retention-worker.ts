import { parentPort, workerData } from "node:worker_threads";
import { openRawSqlite } from "../db/sqlite-shim.js";
import { DatabaseRetentionService, type DatabaseRetentionPolicy } from "./database-retention.js";

const port = parentPort!;
const { dbPath, policy } = workerData as { dbPath: string; policy: DatabaseRetentionPolicy };
const sqlite = await openRawSqlite(dbPath);
const retention = new DatabaseRetentionService(sqlite, policy);
port.once("message", () => retention.stop());

try {
  sqlite.exec("PRAGMA busy_timeout = 0; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON");
  const report = await retention.runOnce({ dryRun: false });
  const processed = Object.values(report.processed).reduce((sum, count) => sum + count, 0);
  console.log(`[retention] Completed ${report.batches} batch(es), processed ${processed} row(s).`);
} finally {
  sqlite.close();
}
port.postMessage("finished");
port.close();
