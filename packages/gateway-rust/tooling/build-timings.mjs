// Run from the checkout whose local gateway builds you want to inspect.
import { createReadStream } from 'node:fs';
import { lstat, readFile, readdir, realpath } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';

// Cargo reports wall time (including its own lock waits). Only use a single
// unambiguous Cargo duration; parallel or nested builds can overlap.
export async function timing(run, lines, now = Date.now()) {
  const elapsed = run.status === 'finished' ? run.duration_ms : now - Date.parse(run.started_at);
  if (!Number.isFinite(elapsed) || elapsed < 0) throw new Error('Invalid run duration');
  const waits = [];
  const builds = [];
  let waiting = false;
  for await (const line of lines) {
    if (/^\[rust queue\] waiting (?:up to \d+s )?for /.test(line)) waiting = true;
    const queue = /^\[rust queue\] acquired after (\d+) ms(?: \(command deadline \d+s\))?$/.exec(line);
    if (queue) waits.push(Number(queue[1]));
    const cargo = /^\s*Finished `[^`]+` profile .* in (?:(\d+)m )?([\d.]+)s$/.exec(line);
    if (cargo) builds.push(Math.round((Number(cargo[1] ?? 0) * 60 + Number(cargo[2])) * 1000));
  }
  const pending = waiting && waits.length === 0 && run.status === 'running';
  return {
    mode: run.mode, status: pending ? 'waiting at last log' : run.status,
    exit: run.exit ?? null, elapsed_ms: elapsed,
    queue_ms: waits.length === 1 ? waits[0] : null,
    cargo_ms: builds.length === 1 ? builds[0] : null,
  };
}

async function report() {
  const root = await realpath(process.cwd());
  for (const lane of ['cargo-runs', 'contract-runs']) {
    const base = join(root, '.jait/artifacts/gateway-rust', lane);
    let entries;
    try {
      if (await realpath(base) !== base) throw new Error('Unexpected symlink in evidence path');
      entries = await readdir(base, { withFileTypes: true });
    } catch (error) {
      if (error.code === 'ENOENT') continue;
      throw error;
    }
    const runs = [];
    for (const entry of entries) {
      if (!entry.isDirectory() || !entry.name.startsWith('run-')) continue;
      const dir = join(base, entry.name);
      try {
        const meta = join(dir, 'run.json');
        if (!(await lstat(meta)).isFile()) throw new Error('Expected regular metadata file');
        const run = JSON.parse(await readFile(meta, 'utf8'));
        if (!Number.isFinite(Date.parse(run.started_at))) throw new Error('Invalid start time');
        runs.push({ run, dir, id: entry.name });
      } catch (error) {
        console.error(entry.name, error.message);
        process.exitCode = 1;
      }
    }
    runs.sort((a, b) => Date.parse(b.run.started_at) - Date.parse(a.run.started_at));
    console.log(`${lane}: latest ${Math.min(10, runs.length)} of ${runs.length} readable receipts`);
    const rows = [];
    for (const { run, dir, id } of runs.slice(0, 10)) {
      try {
        const log = join(dir, 'validation.log');
        if (!(await lstat(log)).isFile()) throw new Error('Expected regular log file');
        const lines = createInterface({ input: createReadStream(log), crlfDelay: Infinity });
        rows.push({ id, ...await timing(run, lines) });
      } catch (error) {
        console.error(id, error.message);
        process.exitCode = 1;
      }
    }
    if (rows.length) console.table(rows);
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) await report();
