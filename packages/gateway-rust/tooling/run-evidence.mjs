import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, realpathSync, renameSync, writeFileSync, writeSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { randomUUID } from 'node:crypto';
import { performance } from 'node:perf_hooks';

export function evidenceDirectory(root, category) {
  const path = resolve(root, '.jait/artifacts/gateway-rust', category);
  let ancestor = path;
  while (!existsSync(ancestor)) ancestor = dirname(ancestor);
  if (realpathSync(ancestor) !== resolve(realpathSync(root), relative(root, ancestor))) {
    throw new Error('Rust run evidence must not traverse symlinks');
  }
  mkdirSync(path, { recursive: true });
  return path;
}

export function writeEvidence(path, value) {
  const temporary = `${path}.${randomUUID()}.tmp`;
  writeFileSync(temporary, JSON.stringify(value, null, 2) + '\n', { mode: 0o600, flag: 'wx' });
  renameSync(temporary, path);
}

export function startRun(root, category, detail) {
  const directory = mkdtempSync(join(evidenceDirectory(root, category), 'run-'));
  const log = join(directory, 'validation.log');
  closeSync(openSync(log, 'wx', 0o600));
  const metadata = join(directory, 'run.json');
  const status = { format: 1, source_root: root, pid: process.pid, started_at: new Date().toISOString(), status: 'running', ...detail };
  function update(fields) {
    Object.assign(status, fields);
    writeEvidence(metadata, status);
  }
  update({});
  console.error(`[rust] run evidence: ${directory}`);
  return { directory, log, update };
}

/** Retain the output as it arrives, even if a terminal loses its output buffer. */
export async function recordChild(child, log, onPid, replay = false) {
  const fd = openSync(log, 'a');
  // The replay index stores signed byte lengths, positive for stdout and
  // negative for stderr. Keep only one copy of potentially large Cargo logs.
  const chunks = replay ? [] : undefined;
  const tee = (stream, output) => stream.on('data', chunk => {
    writeSync(fd, chunk);
    if (chunks) {
      const length = output === process.stdout ? chunk.length : -chunk.length;
      if (chunks.at(-1) * length > 0) chunks[chunks.length - 1] += length;
      else chunks.push(length);
    }
    if (!output.write(chunk)) {
      stream.pause();
      output.once('drain', () => stream.resume());
    }
  });
  tee(child.stdout, process.stdout);
  tee(child.stderr, process.stderr);
  let error;
  child.once('error', failure => { error = failure.message; });
  const completion = new Promise(resolve => child.once('close', (exit, signal) => resolve({ exit, signal, error })));
  onPid(child.pid);
  try {
    const result = await completion;
    if (chunks) writeEvidence(join(dirname(log), 'channels.json'), chunks);
    return result;
  } finally { closeSync(fd); }
}

export async function finishRun(run, child, started, replay = false) {
  const result = await recordChild(child, run.log, child_pid => run.update({ child_pid }), replay);
  run.update({ ...result, status: 'finished', duration_ms: Math.round(performance.now() - started), finished_at: new Date().toISOString() });
  if (result.error) console.error(result.error);
  return result.exit ?? 1;
}
