// Internal worker. Keep the queue lock until the last executable is copied.
// The caller supplies the source checkout as cwd, including for a frozen run.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { closeSync, constants, copyFileSync, mkdirSync, openSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join, resolve, sep } from 'node:path';
import { writeEvidence } from './run-evidence.mjs';
import { holdsRustBuildQueue, spawnRustCommand } from './rust-build-queue.mjs';

const root = process.cwd();
if (!holdsRustBuildQueue(root)) {
  const child = spawnRustCommand(root, process.execPath, process.argv.slice(1), {
    stdio: 'inherit', env: { ...process.env, JAIT_MATRIX_REQUEST_MS: String(Date.now()) },
  });
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill(signal));
  const [code] = await once(child, 'close');
  process.exitCode = code ?? 1;
} else {
  const work = process.env.JAIT_DISPOSABLE_DIR;
  const suites = process.argv.slice(2);
  const integrationSuites = new Set([
    'question_registry_snapshot', 'session_search_order', 'user_question_requests',
    'application_mounts',
    'browser_screenshot_mounts',
    'mobile_consent_decisions',
    'preview_file_mounts',
    'secret_input_requests',
    'session_unread_count',
  ]);
  if (!suites.length || suites.some(name => !/^binary_[a-z0-9_]+$/.test(name) && !integrationSuites.has(name))) {
    throw Error('Invalid matrix suites');
  }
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
  // Single-flight handoff only. Never accept a build completed before this
  // request, or trust a Cargo path without rechecking the copied bytes.
  const names = ['jait-gateway', ...suites];
  const bin = join(work, 'bin');
  mkdirSync(bin);
  const digest = () => execFileSync('sha256sum', ['--', ...names], { cwd: bin, encoding: 'utf8' });
  const scratch = new Set(['JAIT_MATRIX_REQUEST_MS', 'JAIT_DISPOSABLE_DIR', 'CARGO_TARGET_DIR', 'TMPDIR', 'TMP', 'TEMP']);
  const settings = Object.entries(process.env).filter(([key]) => !scratch.has(key)).sort();
  const key = createHash('sha256').update(JSON.stringify([root, names, settings])).digest('hex');
  const handoff = join(target, '.matrix-handoff.json');
  function copy(name, path) {
    if (!path.startsWith(target + sep) || realpathSync.native(path) !== path) throw Error('Unexpected artifact for ' + name);
    copyFileSync(path, join(bin, name), constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE);
  }
  function reuse() {
    let previous;
    try { previous = JSON.parse(readFileSync(handoff, 'utf8')); }
    catch (error) { if (error.code === 'ENOENT') return false; throw error; }
    if (previous.key !== key || !(previous.finished > Number(process.env.JAIT_MATRIX_REQUEST_MS))
        || previous.finished > Date.now()) return false;
    for (const name of names) copy(name, previous.paths[name]);
    if (digest() !== previous.hashes) throw Error('Shared matrix executables changed');
    return true;
  }
  function compile() {
    const paths = {};
    const pending = new Set(names);
    const log = join(work, 'build.jsonl');
    const fd = openSync(log, 'wx');
    const started = performance.now();
    try {
      execFileSync(process.execPath, ['packages/gateway-rust/run.mjs', 'test', '-p', 'jait-gateway',
        '--no-run', '--message-format=json-render-diagnostics', ...suites.flatMap(name => ['--test', name])],
      { stdio: ['ignore', fd, 'inherit'] });
    } finally { closeSync(fd); }
    const stats = { cargo_ms: Math.round(performance.now() - started), artifacts: 0, fresh: 0 };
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
      copy(name, path);
      paths[name] = path;
      pending.delete(name);
    }
    if (pending.size) throw Error('Missing Cargo artifacts: ' + [...pending].join(', '));
    return { stats, paths };
  }
  const shared = process.platform === 'linux' && process.env.JAIT_MATRIX_REQUEST_MS && reuse();
  const { stats, paths } = shared ? { stats: { shared: true, cargo_ms: 0, artifacts: 0, fresh: 0 } } : compile();
  check();
  const hashes = digest();
  if (paths && process.env.JAIT_MATRIX_REQUEST_MS) {
    writeEvidence(handoff, { key, paths, hashes, finished: Date.now() });
  }
  writeFileSync(join(work, 'build-stats.json'), JSON.stringify(stats), { flag: 'wx' });
  process.stdout.write(hashes);
}
