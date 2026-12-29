// Internal worker. Keep the queue lock until the last executable is copied.
// The caller supplies the source checkout as cwd, including for a frozen run.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { closeSync, constants, copyFileSync, mkdirSync, openSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join, resolve, sep } from 'node:path';
import { holdsRustBuildQueue, spawnRustCommand } from './rust-build-queue.mjs';

const root = process.cwd();
if (!holdsRustBuildQueue(root)) {
  const child = spawnRustCommand(root, process.execPath, process.argv.slice(1), { stdio: 'inherit' });
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill(signal));
  const [code] = await once(child, 'close');
  process.exitCode = code ?? 1;
} else {
  const work = process.env.JAIT_DISPOSABLE_DIR;
  const suites = process.argv.slice(2);
  if (!suites.length || suites.some(name => !/^binary_\w+$/.test(name))) throw Error('Invalid matrix suites');
  const target = resolve('.jait/artifacts/gateway-rust-target/debug');
  const check = () => {
    const list = readFileSync(join(work, 'inputs.sha256'));
    if (createHash('sha256').update(list).digest('hex') !== process.env.JAIT_MATRIX_INPUTS_SHA256) {
      throw Error('Batch input list changed');
    }
    for (const line of list.toString().trimEnd().split('\n')) {
      const file = line.slice(66);
      if (!file.startsWith(root + sep) || realpathSync.native(file) !== file) throw Error('Unexpected input: ' + file);
    }
    // stdout carries only binary hashes. Send changed file names straight to the terminal.
    execFileSync('sha256sum', ['--quiet', '--strict', '-c', '-'], { input: list, stdio: ['pipe', 2, 'inherit'] });
  };
  check();
  const log = join(work, 'build.jsonl');
  const fd = openSync(log, 'wx');
  const started = performance.now();
  try {
    execFileSync(process.execPath, ['packages/gateway-rust/run.mjs', 'test', '-p', 'jait-gateway',
      '--no-run', '--message-format=json-render-diagnostics', ...suites.flatMap(name => ['--test', name])],
    { stdio: ['ignore', fd, 'inherit'] });
  } finally { closeSync(fd); }
  const stats = { cargo_ms: Math.round(performance.now() - started), artifacts: 0, fresh: 0 };
  const pending = new Set(['jait-gateway', ...suites]);
  const bin = join(work, 'bin');
  mkdirSync(bin);
  for (const line of readFileSync(log, 'utf8').trimEnd().split('\n')) {
    const row = JSON.parse(line);
    if (row.reason !== 'compiler-artifact') continue;
    stats.artifacts++;
    if (row.fresh === true) stats.fresh++;
    if (!row.executable) continue;
    const { name, kind } = row.target;
    if (!pending.has(name)) continue;
    const path = realpathSync(row.executable);
    if (!path.startsWith(target + sep) || kind.length !== 1 || kind[0] !== (name === 'jait-gateway' ? 'bin' : 'test')) {
      throw Error('Unexpected artifact for ' + name);
    }
    copyFileSync(path, join(bin, name), constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE);
    pending.delete(name);
  }
  if (pending.size) throw Error('Missing Cargo artifacts: ' + [...pending].join(', '));
  check();
  writeFileSync(join(work, 'build-stats.json'), JSON.stringify(stats), { flag: 'wx' });
  execFileSync('sha256sum', ['--', 'jait-gateway', ...suites], { cwd: bin, stdio: 'inherit' });
}
