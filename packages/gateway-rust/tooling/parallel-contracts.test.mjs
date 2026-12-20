import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, writeFileSync, readFileSync, readdirSync, existsSync, copyFileSync, rmSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { delimiter, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { homedir } from 'node:os';
import { performance } from 'node:perf_hooks';
import { parallelContracts, execute, failureLogTail } from './parallel-contracts.mjs';

const scratchRoots = new Set();
after(() => {
  for (const path of scratchRoots) rmSync(path, { recursive: true, force: true, maxRetries: 3 });
});

const artifacts = fileURLToPath(new URL('../../../.jait/artifacts/parallel-contract-tests/', import.meta.url));
mkdirSync(artifacts, { recursive: true });
function fixture(bodies, names = []) {
  const root = mkdtempSync(join(artifacts, 'run-'));
  scratchRoots.add(root);
  mkdirSync(join(root, 'crate'));
  const manifest = join(root, 'crate/Cargo.toml');
  writeFileSync(manifest, '');
  const suites = bodies.map((body, index) => {
    const executable = join(root, 'suite-' + index + '.mjs');
    writeFileSync(executable, '#!/usr/bin/env node\n' + body, { mode: 0o755 });
    return { reason: 'compiler-artifact', profile: { test: true }, target: { name: names[index] ?? 'suite-' + index, kind: ['test'] }, executable };
  });
  const cargo = join(root, 'fake-cargo.mjs');
  writeFileSync(cargo, '#!/usr/bin/env node\n' + `
import fs from 'node:fs';
fs.appendFileSync(${JSON.stringify(join(root, 'builds'))}, JSON.stringify(process.argv.slice(2)) + '\\n');
fs.appendFileSync(${JSON.stringify(join(root, 'build-envs'))}, JSON.stringify({jobs: process.env.CARGO_BUILD_JOBS}) + '\\n');
const selected = process.argv.flatMap((arg, index) => arg === '--test' ? [process.argv[index + 1]] : []);
for (const suite of ${JSON.stringify(suites)}) {
  if (!selected.length || selected.includes(suite.target.name)) console.log(JSON.stringify(suite));
}
`, { mode: 0o755 });
  return { cargo, manifest, root, target: join(root, 'target'), reportRoot: join(root, '.jait/reports'), suites };
}
const report = f => JSON.parse(readFileSync(join(f.reportRoot, readdirSync(f.reportRoot).find(name => name.startsWith('run-')), 'report.json'), 'utf8'));
function seedTimings(f, durations) {
  mkdirSync(f.reportRoot, { recursive: true });
  const value = {
    format: 1, manifest: f.manifest, target: f.target,
    suites: Object.fromEntries(durations.map((duration, index) => [
      JSON.stringify([f.suites[index].target.name, f.suites[index].target.kind]), duration,
    ])),
  };
  writeFileSync(join(f.reportRoot, 'suite-timings.json'), JSON.stringify(value));
}
function contractCli(f) {
  mkdirSync(join(f.root, 'tests/contract'), { recursive: true });
  mkdirSync(join(f.root, 'packages/gateway-rust/tooling'), { recursive: true });
  const runner = join(f.root, 'tests/contract/run.mjs');
  copyFileSync(fileURLToPath(new URL('../../../tests/contract/run.mjs', import.meta.url)), runner);
  for (const script of ['parallel-contracts.mjs', 'rust-build-queue.mjs', 'run-evidence.mjs', 'rust-build-resources.mjs']) {
    copyFileSync(fileURLToPath(new URL(script, import.meta.url)), join(f.root, 'packages/gateway-rust/tooling', script));
  }
  const env = { ...process.env, CARGO: f.cargo, FIXTURE: f.root, JAIT_RUST_BUILD_QUEUE_ROOT: f.root };
  delete env.JAIT_RUST_BUILD_QUEUE_HELD;
  return (args, extra = {}) => spawnSync(process.execPath, [runner, ...args], {
    cwd: '/', env: { ...env, ...extra }, encoding: 'utf8', timeout: 10000,
  });
}
const markerBody = (index, code = '') => `
import fs from 'node:fs';
const directory = process.env.FIXTURE;
const mark = name => fs.writeFileSync(directory + '/' + name, '');
const exists = name => fs.existsSync(directory + '/' + name);
const wait = async name => {
  const deadline = Date.now() + 5000;
  while (!exists(name)) {
    if (Date.now() > deadline) throw Error('Timed out: ' + name);
    await new Promise(r => setTimeout(r, 10));
  }
};
fs.appendFileSync(directory + '/events', 'start ${index}\\n');
${code}
fs.appendFileSync(directory + '/events', 'end ${index}\\n');
`;

test('failure tails preserve the existing UTF-16 suffix for ASCII, Unicode and malformed UTF-8 logs', () => {
  const f = fixture([]);
  const path = join(f.root, 'failure.log');
  for (const body of [
    Buffer.alloc(0),
    Buffer.from('short log'),
    Buffer.from('ascii'.repeat(20_000)),
    Buffer.from('\u4e2d'.repeat(20_001)),
    Buffer.from('\u{1f980}'.repeat(10_001)),
    Buffer.from(('prefix-\u{1f980}-\u4e2d-\u00e9\n').repeat(10_001)),
    Buffer.from('\u{1f980}' + 'x'.repeat(7999)),
    Buffer.concat([Buffer.alloc(50_001, 0x61), Buffer.from([0xf0, 0x9f, 0xa6])]),
    Buffer.concat([Buffer.alloc(50_001, 0xff), Buffer.from('\u4e2d'.repeat(10_001))]),
  ]) {
    writeFileSync(path, body);
    assert.equal(failureLogTail(path), body.toString('utf8').slice(-8000));
  }
  assert.throws(() => failureLogTail(join(f.root, 'missing.log')), { code: 'ENOENT' });
});

test('large failure diagnostics read at most 64 KiB instead of the full log', {
  skip: process.platform !== 'linux' || !existsSync('/proc/self/io'),
}, () => {
  const f = fixture([]);
  const path = join(f.root, 'large-failure.log');
  writeFileSync(path, Buffer.alloc(16 * 1024 * 1024, 0x61));
  const readCharacters = () => Number(/^rchar:\s+(\d+)$/m.exec(readFileSync('/proc/self/io', 'utf8'))[1]);
  const before = readCharacters();
  const tail = failureLogTail(path);
  const bytesRead = readCharacters() - before;
  assert.equal(tail, 'a'.repeat(8000));
  assert.ok(bytesRead <= 64 * 1024, `diagnostics read ${bytesRead} bytes for an 8000-character tail`);
  writeFileSync(join(f.root, 'failure-read-budget.json'), JSON.stringify({ sourceBytes: 16 * 1024 * 1024, bytesRead }, null, 2) + '\n');
});

test('large-log benchmark compares identical failure text with the previous full-read implementation', () => {
  const f = fixture([]);
  const path = join(f.root, 'benchmark-failure.log');
  writeFileSync(path, Buffer.alloc(16 * 1024 * 1024, 0x61));
  const measure = run => {
    const times = [];
    for (let index = 0; index < 3; index++) {
      const started = performance.now();
      assert.equal(run(), 'a'.repeat(8000));
      times.push(performance.now() - started);
    }
    return times.sort((a, b) => a - b)[1];
  };
  const fullReadMs = measure(() => readFileSync(path, 'utf8').slice(-8000));
  const tailReadMs = measure(() => failureLogTail(path));
  const result = {
    scope: 'Warm local 16 MiB ASCII failure log; median of three reads, same final 8000 UTF-16 units. Not a compiler or full-suite benchmark.',
    sourceBytes: 16 * 1024 * 1024, fullReadMs, tailReadMs,
  };
  writeFileSync(join(f.root, 'failure-tail-benchmark.json'), JSON.stringify(result, null, 2) + '\n');
  console.log('Failure tail benchmark: ' + JSON.stringify(result) + '; evidence: ' + join(f.root, 'failure-tail-benchmark.json'));
});

test('compiles once and executes every discovered target with exactly three concurrent workers', async () => {
  const f = fixture([
    markerBody(0, "mark('zero'); await wait('one'); await wait('two'); await new Promise(r => setTimeout(r, 100));"),
    markerBody(1, "mark('one'); await wait('zero'); await wait('two'); await new Promise(r => setTimeout(r, 100));"),
    markerBody(2, "if (!process.cwd().endsWith('/crate')) throw Error('wrong cwd'); if (process.env.RUST_TEST_THREADS !== '4') throw Error('wrong thread bound'); mark('two'); await wait('zero'); await wait('one');"),
    markerBody(3),
  ]);
  assert.equal(await parallelContracts({ ...f, env: { ...process.env, FIXTURE: f.root } }), true);
  const commands = readFileSync(join(f.root, 'builds'), 'utf8').trim().split('\n').map(JSON.parse);
  assert.equal(commands.length, 1);
  assert.ok(commands[0].includes('--no-run'));
  assert.ok(commands[0].includes('--locked'));
  const events = readFileSync(join(f.root, 'events'), 'utf8').trim().split('\n');
  let active = 0, maximum = 0;
  for (const event of events) { active += event.startsWith('start') ? 1 : -1; maximum = Math.max(maximum, active); }
  assert.equal(maximum, 3);
  assert.equal(active, 0);
  assert.equal(report(f).discovered, 4);
  assert.equal(report(f).completed, 4);
  assert.equal(report(f).passed, true);
});

test('slow ordinary suites start early without displacing translated/source-review priorities or omitting new suites', async () => {
  const f = fixture(
    Array.from({ length: 5 }, (_, index) => markerBody(index)),
    ['fast', 'slow', 'tail_static', 'source_review', 'new'],
  );
  seedTimings(f, [10, 1000, 1, 1]);
  assert.equal(await parallelContracts({ ...f, workers: 1, env: { ...process.env, FIXTURE: f.root } }), true);
  const starts = readFileSync(join(f.root, 'events'), 'utf8').trim().split('\n').filter(line => line.startsWith('start'));
  assert.deepEqual(starts, ['start 2', 'start 3', 'start 1', 'start 0', 'start 4']);
  assert.equal(report(f).discovered, 5);
  assert.equal(report(f).completed, 5);
});

test('invalid or foreign scheduling hints never hide discovered suites', async () => {
  for (const invalid of ['{', 'duration', 'target']) {
    const f = fixture([markerBody(0), markerBody(1)]);
    seedTimings(f, [10, 1000]);
    const path = join(f.reportRoot, 'suite-timings.json');
    const value = JSON.parse(readFileSync(path, 'utf8'));
    if (invalid === 'duration') value.suites[JSON.stringify(['suite-1', ['test']])] = -1;
    if (invalid === 'target') value.target += '-another-source';
    writeFileSync(path, invalid === '{' ? '{' : JSON.stringify(value));
    assert.equal(await parallelContracts({ ...f, workers: 1, env: { ...process.env, FIXTURE: f.root } }), true);
    assert.equal(report(f).completed, 2);
    assert.equal(readFileSync(join(f.root, 'events'), 'utf8'), 'start 0\nend 0\nstart 1\nend 1\n');
  }
});

test('failed suites and documentation checks do not replace successful timing hints', async () => {
  for (const docsFail of [false, true]) {
    const f = fixture([markerBody(0, docsFail ? '' : 'process.exitCode = 17;')]);
    if (docsFail) {
      writeFileSync(f.cargo, readFileSync(f.cargo, 'utf8')
        .replace("import fs from 'node:fs';", "import fs from 'node:fs'; if (process.argv.includes('--doc')) process.exit(19);")
        .replace('"kind":["test"]', '"kind":["lib"]'));
    }
    seedTimings(f, [100]);
    const path = join(f.reportRoot, 'suite-timings.json');
    const before = readFileSync(path, 'utf8');
    assert.equal(await parallelContracts({ ...f, workers: 1, env: { ...process.env, FIXTURE: f.root } }), false);
    assert.equal(readFileSync(path, 'utf8'), before);
    assert.equal(report(f).passed, false);
  }
});

function executing(pid) {
  try {
    process.kill(pid, 0);
    if (process.platform === 'linux' && /\) Z /.test(readFileSync('/proc/' + pid + '/stat', 'utf8'))) return false;
    return true;
  } catch { return false; }
}

function virtualCleanupGroup(t, exitOn) {
  const original = process.kill;
  const signals = [];
  let present = true, signalled;
  const term = new Promise(resolve => { signalled = resolve; });
  t.mock.method(process, 'kill', (pid, signal) => {
    if (pid >= 0) return original(pid, signal);
    if (signal === 0) {
      if (!present) throw Object.assign(new Error('group exited'), { code: 'ESRCH' });
      return true;
    }
    signals.push({ signal, at: performance.now() });
    if (signal === exitOn) present = false;
    if (signal === 'SIGTERM') signalled();
    return true;
  });
  return { term, signals };
}

test('cleanup finishes without another event-loop delay when TERM has already removed the group', {
  skip: process.platform === 'win32',
}, async t => {
  const f = fixture([]);
  const group = virtualCleanupGroup(t, 'SIGTERM');
  let completed = false;
  const result = execute(process.execPath, ['-e', ''], {
    cwd: f.root, env: process.env, log: join(f.root, 'clean.log'), signal: new AbortController().signal,
  }).then(value => { completed = true; return value; });
  try {
    await group.term;
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(completed, true, 'an already absent group must not pay the fixed grace sleep');
  } finally { await result; }
  assert.deepEqual(group.signals.map(value => value.signal), ['SIGTERM']);
});

test('cleanup retains the full TERM grace before KILL for a resistant group', {
  skip: process.platform === 'win32',
}, async t => {
  const f = fixture([]);
  const group = virtualCleanupGroup(t, 'SIGKILL');
  const result = await execute(process.execPath, ['-e', ''], {
    cwd: f.root, env: process.env, log: join(f.root, 'resistant.log'), signal: new AbortController().signal,
  });
  assert.equal(result.code, 0);
  assert.deepEqual(group.signals.map(value => value.signal), ['SIGTERM', 'SIGKILL']);
  assert.ok(group.signals[1].at - group.signals[0].at >= 299, 'resistant children retain their 300ms TERM grace');
});

test('real cooperative descendants are stopped promptly without weakening cleanup', {
  skip: process.platform === 'win32',
}, async t => {
  const f = fixture([]);
  t.after(() => {
    for (let index = 0; index < 3; index++) {
      const path = join(f.root, `sample-${index}-pid`);
      if (!existsSync(path)) continue;
      const pid = Number(readFileSync(path, 'utf8'));
      if (!executing(pid)) continue;
      try { process.kill(pid, 'SIGKILL'); }
      catch (error) { if (error.code !== 'ESRCH') throw error; }
    }
  });
  const descendant = `
    const fs = require('node:fs');
    const prefix = process.env.FIXTURE + '/' + process.env.LABEL;
    process.on('SIGTERM', () => { fs.writeFileSync(prefix + '-stopped', String(Date.now())); process.exit(0); });
    fs.writeFileSync(prefix + '-ready', '');
    setInterval(() => {}, 1000);
  `;
  const leader = join(f.root, 'leader.mjs');
  writeFileSync(leader, `
    import {spawn} from 'node:child_process';
    import fs from 'node:fs';
    const prefix = process.env.FIXTURE + '/' + process.env.LABEL;
    const child = spawn(process.execPath, ['-e', ${JSON.stringify(descendant)}], {stdio:'ignore'});
    fs.writeFileSync(prefix + '-pid', String(child.pid));
    const ready = setInterval(() => {
      if (fs.existsSync(prefix + '-ready')) { clearInterval(ready); process.exit(0); }
    }, 5);
  `);
  const samples = [];
  for (let index = 0; index < 3; index++) {
    const label = 'sample-' + index;
    const started = performance.now();
    const result = await execute(process.execPath, [leader], {
      cwd: f.root, env: { ...process.env, FIXTURE: f.root, LABEL: label },
      log: join(f.root, label + '.log'), signal: AbortSignal.timeout(5000),
    });
    assert.equal(result.code, 0, JSON.stringify(result));
    assert.equal(executing(Number(readFileSync(join(f.root, label + '-pid'), 'utf8'))), false);
    const stoppedAt = Number(readFileSync(join(f.root, label + '-stopped'), 'utf8'));
    samples.push({ totalMs: performance.now() - started, afterTermMs: Date.now() - stoppedAt });
  }
  writeFileSync(join(f.root, 'cleanup-benchmark.json'), JSON.stringify({
    scope: 'Three controlled Node leaders leave one cooperative descendant each; all descendants confirmed stopped. Not a compiler or full-suite benchmark.',
    samples,
  }, null, 2) + '\n');
  console.log('Cooperative cleanup fixture: ' + JSON.stringify(samples) + '; evidence: ' + join(f.root, 'cleanup-benchmark.json'));
});

test('a failing suite cancels resistant peers and their descendants and never starts queued suites', {
  skip: process.platform === 'win32',
}, async () => {
  const f = fixture([
    markerBody(0, "await wait('peer-pid'); process.exitCode = 17;"),
    markerBody(1, `
const { spawn } = await import('node:child_process');
process.on('SIGTERM', () => {});
const peer = spawn(process.execPath, ['-e', "process.on('SIGTERM', () => {});setInterval(() => {}, 1000)"], { stdio: 'ignore' });
fs.writeFileSync(directory + '/peer-pid', String(peer.pid));
fs.writeFileSync(directory + '/leader-pid', String(process.pid));
await new Promise(r => setTimeout(r, 30000));
`),
    markerBody(2, "mark('queued-started');"),
  ]);
  assert.equal(await parallelContracts({ ...f, workers: 2, env: { ...process.env, FIXTURE: f.root } }), false);
  assert.equal(existsSync(join(f.root, 'queued-started')), false);
  assert.equal(report(f).results.find(result => result.index === 0).cancelled, false);
  for (const name of ['peer-pid', 'leader-pid']) assert.equal(executing(Number(readFileSync(join(f.root, name), 'utf8'))), false, name);
  assert.equal(report(f).passed, false);
});

test('an explicit cancellation drains every active suite', { skip: process.platform === 'win32' }, async () => {
  const f = fixture([markerBody(0, "mark('ready'); await new Promise(r => setTimeout(r, 30000));")]);
  const controller = new AbortController();
  const pending = parallelContracts({ ...f, env: { ...process.env, FIXTURE: f.root }, signal: controller.signal });
  const deadline = Date.now() + 5000;
  while (!existsSync(join(f.root, 'ready'))) {
    assert.ok(Date.now() < deadline, 'suite did not start');
    await new Promise(r => setTimeout(r, 10));
  }
  controller.abort();
  assert.equal(await pending, false);
  assert.equal(report(f).passed, false);
});

test('compile failure and empty artifact output cannot issue passing evidence', async () => {
  for (const body of ['process.exitCode = 12;', "console.log('not-json');"]) {
    const f = fixture([markerBody(0, "mark('unexpected');")]);
    writeFileSync(f.cargo, '#!/usr/bin/env node\n' + body, { mode: 0o755 });
    await assert.rejects(parallelContracts({ ...f, env: { ...process.env, FIXTURE: f.root } }), /compilation failed|no test executables|Malformed Cargo/);
    assert.equal(existsSync(join(f.root, 'unexpected')), false);
    assert.equal(report(f).passed, false);
  }
});

test('spawn failure returns a failed child result', async () => {
  const f = fixture([]);
  const result = await execute(join(f.root, 'missing-program'), [], {
    cwd: f.root, env: process.env, log: join(f.root, 'missing.log'), signal: new AbortController().signal,
  });
  assert.equal(result.code, null);
  assert.match(result.error, /ENOENT/);
});

test('the full contract CLI routes through parallel discovery from any working directory', () => {
  const f = fixture([markerBody(0), markerBody(1)]);
  const cli = contractCli(f);
  const result = cli(['test']);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /2 test executables with 3 workers/);
  const faster = cli(['test'], { JAIT_CONTRACT_WORKERS: '6' });
  assert.equal(faster.status, 0, faster.stderr);
  assert.match(faster.stderr, /2 test executables with 6 workers/);
  const invalid = cli(['test'], { JAIT_CONTRACT_WORKERS: '17' });
  assert.notEqual(invalid.status, 0);
  assert.match(invalid.stderr, /Expected 1–16 suite workers/);
  const directory = join(f.root, '.jait/artifacts/contract-parallel');
  const evidence = JSON.parse(readFileSync(join(directory, readdirSync(directory)[0], 'report.json'), 'utf8'));
  assert.equal(evidence.passed, true);
  assert.equal(evidence.completed, 2);
});

test('translated reports pin Bun on PATH for child processes and reject incompatible overrides', () => {
  const f = fixture([]);
  const runtime = join(f.root, 'reference-runtime');
  mkdirSync(runtime);
  const bun = join(runtime, 'bun');
  writeFileSync(bun, "#!/usr/bin/env node\nconsole.log('1.4.0');\n", { mode: 0o755 });
  const observed = join(f.root, 'runtime.json');
  writeFileSync(f.cargo, '#!/usr/bin/env node\n' + `
import { spawnSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
const child = spawnSync('bun', ['--version'], {encoding:'utf8'});
writeFileSync(${JSON.stringify(observed)}, JSON.stringify({
  status:child.status, version:child.stdout?.trim(), args:process.argv.slice(2),
}));
process.exitCode = child.status ?? 1;
`, { mode: 0o755 });
  try {
    const cli = contractCli(f);
    const env = {
      PATH: [dirname(process.execPath), '/usr/bin', '/bin'].join(delimiter),
      JAIT_CONTRACT_BUN: bun,
    };
    const result = cli(['translated-report', '--profile', 'scanners'], env);
    assert.equal(result.status, 0, result.stderr);
    const child = JSON.parse(readFileSync(observed, 'utf8'));
    assert.equal(child.status, 0);
    assert.equal(child.version, '1.4.0');
    assert.deepEqual(child.args.slice(-5), ['--bin', 'translated-contract', '--', '--profile', 'scanners']);
    rmSync(observed);
    writeFileSync(bun, "#!/usr/bin/env node\nconsole.log('0.0.0');\n", { mode: 0o755 });
    const incompatible = cli(['translated-report'], env);
    assert.notEqual(incompatible.status, 0);
    assert.match(incompatible.stderr, /Contract tests require Bun 1\.4\.0/);
    assert.equal(existsSync(observed), false);
  } finally { rmSync(f.root, { recursive: true, force: true }); }
});

test('focused parallel CLI compiles only the selected suites and retains the worker bound', () => {
  const f = fixture([
    markerBody(0, "mark('zero'); await wait('one');"),
    markerBody(1, "mark('one'); await wait('zero');"),
    markerBody(2, "throw Error('unselected suite ran');"),
  ]);
  const result = contractCli(f)(['test', '--parallel', '--test', 'suite-0', '--test', 'suite-1'], {
    JAIT_CONTRACT_WORKERS: '2',
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /2 test executables with 2 workers/);
  const commands = readFileSync(join(f.root, 'builds'), 'utf8').trim().split('\n').map(JSON.parse);
  assert.equal(commands.length, 1);
  assert.ok(commands[0].includes('--no-run'));
  assert.equal(commands[0].includes('--parallel'), false);
  assert.deepEqual(commands[0].filter((_, index) => commands[0][index - 1] === '--test'), ['suite-0', 'suite-1']);
  const directory = join(f.root, '.jait/artifacts/contract-parallel');
  const evidence = JSON.parse(readFileSync(join(directory, readdirSync(directory).find(name => name.startsWith('run-')), 'report.json'), 'utf8'));
  assert.equal(evidence.discovered, 2);
  assert.equal(evidence.completed, 2);
  assert.deepEqual(evidence.testTargets, ['suite-0', 'suite-1']);
});

test('focused parallel CLI forwards a test filter and optional exact matching without forwarding them to Cargo discovery', () => {
  const f = fixture([0, 1].map(index => markerBody(index,
    `fs.writeFileSync(directory + '/args-${index}', JSON.stringify(process.argv.slice(2)));`)));
  const cli = contractCli(f);
  for (const testArguments of [['regression'], ['regression', '--exact']]) {
    const result = cli(['test', '--parallel', '--test', 'suite-0', '--test', 'suite-1', '--', ...testArguments]);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stderr, /Filtering test cases/);
    for (const index of [0, 1]) {
      assert.deepEqual(JSON.parse(readFileSync(join(f.root, `args-${index}`), 'utf8')), testArguments);
    }
  }
  const commands = readFileSync(join(f.root, 'builds'), 'utf8').trim().split('\n').map(JSON.parse);
  assert.equal(commands.length, 2);
  for (const args of commands) {
    assert.equal(args.includes('regression'), false);
    assert.equal(args.includes('--exact'), false);
  }
  const directory = join(f.root, '.jait/artifacts/contract-parallel');
  for (const name of readdirSync(directory).filter(name => name.startsWith('run-'))) {
    const value = JSON.parse(readFileSync(join(directory, name, 'report.json'), 'utf8'));
    assert.equal(value.testArguments[0], 'regression');
    assert.equal(value.completed, 2);
  }
});

test('direct, full and focused parallel CLIs honor compiler-job overrides without changing suite workers', () => {
  for (const [extra, expected] of [
    [{}, '2'],
    [{ CARGO_BUILD_JOBS: '1' }, '1'],
    [{ JAIT_BUILD_JOBS: '4' }, '4'],
    [{ CARGO_BUILD_JOBS: '3', JAIT_BUILD_JOBS: '4' }, '3'],
  ]) {
    const f = fixture([markerBody(0)]);
    const cli = contractCli(f);
    for (const args of [
      ['clippy', '--lib'],
      ['test'],
      ['test', '--parallel', '--test', 'suite-0'],
    ]) {
      const result = cli(args, { CARGO_BUILD_JOBS: undefined, JAIT_BUILD_JOBS: undefined, ...extra, JAIT_CONTRACT_WORKERS: '1' });
      assert.equal(result.status, 0, result.stderr);
      if (args[0] === 'test') assert.match(result.stderr, /1 test executables with 1 workers/);
    }
    const jobs = readFileSync(join(f.root, 'build-envs'), 'utf8').trim().split('\n').map(line => JSON.parse(line).jobs);
    assert.deepEqual(jobs, [expected, expected, expected]);
    const runs = join(f.root, '.jait/artifacts/gateway-rust/contract-runs');
    for (const name of readdirSync(runs)) {
      const value = JSON.parse(readFileSync(join(runs, name, 'run.json'), 'utf8'));
      assert.equal(value.build_jobs, expected);
    }
  }
});

test('explicit Cargo compiler-job limits control real cold dependency builds', {
  skip: !existsSync(join(homedir(), '.cargo/bin/cargo')),
}, async () => {
  const f = fixture([]);
  f.cargo = join(homedir(), '.cargo/bin/cargo');
  mkdirSync(join(f.root, 'crate/tests'));
  const names = Array.from({ length: 4 }, (_, index) => 'jait_fixture_dep_' + index);
  writeFileSync(f.manifest, [
    '[package]', 'name = "jait-build-jobs-fixture"', 'version = "0.1.0"', 'edition = "2024"',
    '[dependencies]', ...names.map((name, index) => `${name} = { path = "deps/dep${index}" }`),
  ].join('\n'));
  writeFileSync(join(f.root, 'crate/Cargo.lock'), [
    'version = 4', '[[package]]', 'name = "jait-build-jobs-fixture"', 'version = "0.1.0"',
    'dependencies = [' + names.map(JSON.stringify).join(',') + ']',
    ...names.flatMap(name => ['[[package]]', `name = "${name}"`, 'version = "0.1.0"']),
  ].join('\n'));
  for (const [index, name] of names.entries()) {
    const dependency = join(f.root, 'crate/deps/dep' + index);
    mkdirSync(join(dependency, 'src'), { recursive: true });
    writeFileSync(join(dependency, 'Cargo.toml'), `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2024"\n`);
    writeFileSync(join(dependency, 'src/lib.rs'), 'pub fn value() -> u8 { 1 }');
    writeFileSync(join(dependency, 'build.rs'), `
      use std::{fs::OpenOptions, io::Write};
      fn main() {
        let mut events = OpenOptions::new().create(true).append(true)
          .open(std::env::var("BUILD_EVENTS").unwrap()).unwrap();
        events.write_all(b"start ${index}\\n").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(450));
        events.write_all(b"end ${index}\\n").unwrap();
      }
    `);
  }
  writeFileSync(join(f.root, 'crate/tests/selected.rs'), '#[test] fn selected() { assert_eq!(2 + 2, 4); }');
  const measurements = [];
  for (const jobs of [1, 2, 4]) {
    const events = join(f.root, `build-events-${jobs}`);
    const started = Date.now();
    assert.equal(await parallelContracts({
      ...f, target: join(f.root, 'target-' + jobs), reportRoot: join(f.reportRoot, 'jobs-' + jobs),
      testTargets: ['selected'], workers: 1,
      env: { ...process.env, CARGO_NET_OFFLINE: 'true', CARGO_BUILD_JOBS: String(jobs), BUILD_EVENTS: events },
    }), true);
    let active = 0, maximum = 0, total = 0;
    for (const event of readFileSync(events, 'utf8').trim().split('\n')) {
      active += event.startsWith('start') ? 1 : -1;
      if (event.startsWith('start')) total++;
      maximum = Math.max(maximum, active);
    }
    assert.equal(active, 0);
    assert.equal(total, 4);
    assert.ok(maximum <= jobs, `requested ${jobs} jobs but ran ${maximum} dependency builds`);
    if (jobs === 1) assert.equal(maximum, 1);
    else assert.ok(maximum > 1, 'explicit parallelism was not used');
    measurements.push({ jobs, maximum, ms: Date.now() - started });
  }
  await assert.rejects(parallelContracts({
    ...f, target: join(f.root, 'invalid-jobs-target'), reportRoot: join(f.reportRoot, 'invalid-jobs'),
    testTargets: ['selected'], env: { ...process.env, CARGO_NET_OFFLINE: 'true', CARGO_BUILD_JOBS: 'invalid' },
  }), /Contract compilation failed/);
  writeFileSync(join(f.root, 'build-jobs-benchmark.json'), JSON.stringify({
    scope: 'Controlled cold real-Cargo fixture with four independent 450ms dependency build scripts and separate cold targets. Not a Jait compile-time or production-memory benchmark.',
    measurements,
  }, null, 2) + '\n');
  console.log('Cold Cargo job fixture: ' + JSON.stringify(measurements) + '; evidence: ' + join(f.root, 'build-jobs-benchmark.json'));
});

test('focused serial commands keep Cargo flags while parallel commands reject unsupported selection semantics', () => {
  const f = fixture([markerBody(0)]);
  const cli = contractCli(f);
  const serial = cli(['test', '--test', 'suite-0', 'case_filter', '--', '--nocapture']);
  assert.equal(serial.status, 0, serial.stderr);
  const commands = readFileSync(join(f.root, 'builds'), 'utf8').trim().split('\n').map(JSON.parse);
  assert.equal(commands[0].includes('--no-run'), false);
  assert.deepEqual(commands[0].slice(-5), ['--test', 'suite-0', 'case_filter', '--', '--nocapture']);
  for (const args of [
    ['--test'],
    ['--lib'],
    ['--test', 'suite-0', 'case_filter'],
    ['--test', 'suite-0', '--', '--nocapture'],
    ['--test', 'source_review'],
    ['--', 'case_filter'],
    ['--test', 'suite-0', '--'],
    ['--test', 'suite-0', '--', 'case_filter', '--test-threads=8'],
    ['--test', 'suite-0', '--', 'case_filter', '--exact', '--nocapture'],
  ]) {
    const invalid = cli(['test', '--parallel', ...args]);
    assert.notEqual(invalid.status, 0);
    assert.match(invalid.stderr, /Parallel tests accept only repeated --test <target> selectors/);
  }
  assert.equal(readFileSync(join(f.root, 'builds'), 'utf8').trim().split('\n').length, 1);
});

test('selected runs preserve timing hints for suites outside their selection', async () => {
  const f = fixture([markerBody(0), markerBody(1), markerBody(2, "throw Error('unselected suite ran');")]);
  seedTimings(f, [10, 20, 777]);
  assert.equal(await parallelContracts({
    ...f, testTargets: ['suite-0', 'suite-1'], workers: 2, env: { ...process.env, FIXTURE: f.root },
  }), true);
  const timings = JSON.parse(readFileSync(join(f.reportRoot, 'suite-timings.json'), 'utf8'));
  assert.equal(timings.suites[JSON.stringify(['suite-2', ['test']])], 777);
  assert.equal(report(f).discovered, 2);
  assert.equal(report(f).completed, 2);
});

test('filtered runs preserve full-suite timing hints byte for byte', async () => {
  const f = fixture([markerBody(0)]);
  seedTimings(f, [777]);
  const path = join(f.reportRoot, 'suite-timings.json');
  const before = readFileSync(path, 'utf8');
  assert.equal(await parallelContracts({
    ...f, testTargets: ['suite-0'], testArguments: ['regression', '--exact'],
    env: { ...process.env, FIXTURE: f.root },
  }), true);
  assert.equal(readFileSync(path, 'utf8'), before);
  assert.deepEqual(report(f).testArguments, ['regression', '--exact']);
});

test('real Cargo filtered parallel suites execute only exact regression cases and preserve ordinary substring matching', {
  skip: !existsSync(join(homedir(), '.cargo/bin/cargo')),
}, async () => {
  const f = fixture([]);
  f.cargo = join(homedir(), '.cargo/bin/cargo');
  mkdirSync(join(f.root, 'crate/tests'));
  writeFileSync(f.manifest, '[package]\nname = "jait-filter-fixture"\nversion = "0.1.0"\nedition = "2024"\n');
  writeFileSync(join(f.root, 'crate/Cargo.lock'), 'version = 4\n[[package]]\nname = "jait-filter-fixture"\nversion = "0.1.0"\n');
  for (const name of ['first', 'second']) writeFileSync(join(f.root, 'crate/tests/' + name + '.rs'), `
    #[test] fn regression_case() { std::thread::sleep(std::time::Duration::from_millis(250)); }
    #[test] fn regression_case_extra() { panic!("non-exact case must not run"); }
  `);
  const run = async workers => {
    const started = Date.now();
    assert.equal(await parallelContracts({
      ...f, testTargets: ['first', 'second'], testArguments: ['regression_case', '--exact'],
      workers, env: { ...process.env, CARGO_NET_OFFLINE: 'true' },
    }), true);
    return Date.now() - started;
  };
  await run(2);
  const serialMs = await run(1);
  const parallelMs = await run(2);
  assert.equal(existsSync(join(f.reportRoot, 'suite-timings.json')), false);
  for (const name of readdirSync(f.reportRoot).filter(name => name.startsWith('run-'))) {
    const value = JSON.parse(readFileSync(join(f.reportRoot, name, 'report.json'), 'utf8'));
    assert.deepEqual(value.testArguments, ['regression_case', '--exact']);
    assert.equal(value.completed, 2);
    for (const result of value.results) {
      assert.match(readFileSync(result.log, 'utf8'), /1 passed; 0 failed/);
      assert.match(readFileSync(result.log, 'utf8'), /1 filtered out/);
    }
  }
  assert.equal(await parallelContracts({
    ...f, testTargets: ['first'], testArguments: ['regression_case'],
    env: { ...process.env, CARGO_NET_OFFLINE: 'true' },
  }), false, 'without --exact, the ordinary substring match must also select the failing suffix case');
  writeFileSync(join(f.root, 'filtered-benchmark.json'), JSON.stringify({
    scope: 'Warm real Cargo fixture, the same exact regression case in two targets, serial versus two workers. Unselected suffix cases fail if executed. Not a full-suite or compiler speed benchmark.',
    serialMs, parallelMs,
  }, null, 2) + '\n');
  console.log('Filtered Cargo fixture: serial ' + serialMs + 'ms; parallel ' + parallelMs + 'ms; evidence: ' + join(f.root, 'filtered-benchmark.json'));
});

test('real Cargo selected suites are faster in parallel without running unselected or documentation tests', {
  skip: !existsSync(join(homedir(), '.cargo/bin/cargo')),
}, async () => {
  const f = fixture([]);
  f.cargo = join(homedir(), '.cargo/bin/cargo');
  mkdirSync(join(f.root, 'crate/src'));
  mkdirSync(join(f.root, 'crate/tests'));
  writeFileSync(f.manifest, '[package]\nname = "jait-selected-fixture"\nversion = "0.1.0"\nedition = "2024"\n');
  writeFileSync(join(f.root, 'crate/Cargo.lock'), 'version = 4\n[[package]]\nname = "jait-selected-fixture"\nversion = "0.1.0"\n');
  writeFileSync(join(f.root, 'crate/src/lib.rs'), [
    '/// ```',
    '/// panic!("unselected documentation test ran");',
    '/// ```',
    'pub fn value() -> u8 { 2 }',
    '#[test] fn unselected_unit() { panic!("unselected unit test ran"); }',
  ].join('\n'));
  for (const name of ['first', 'second']) writeFileSync(join(f.root, 'crate/tests/' + name + '.rs'),
    '#[test] fn isolated() { std::thread::sleep(std::time::Duration::from_millis(450)); }');
  writeFileSync(join(f.root, 'crate/tests/unselected.rs'), '#[test] fn excluded() { panic!("unselected suite ran"); }');
  const run = async workers => {
    const started = Date.now();
    assert.equal(await parallelContracts({
      ...f, testTargets: ['first', 'second'], workers, env: { ...process.env, CARGO_NET_OFFLINE: 'true' },
    }), true);
    return Date.now() - started;
  };
  await run(2);
  const serialMs = await run(1);
  const parallelMs = await run(2);
  for (const name of readdirSync(f.reportRoot).filter(name => name.startsWith('run-'))) {
    const directory = join(f.reportRoot, name);
    const value = JSON.parse(readFileSync(join(directory, 'report.json'), 'utf8'));
    assert.equal(value.discovered, 2);
    assert.equal(value.completed, 2);
    assert.deepEqual(value.testTargets, ['first', 'second']);
    assert.equal(existsSync(join(directory, 'doctests.log')), false);
  }
  writeFileSync(join(f.root, 'selected-benchmark.json'), JSON.stringify({
    scope: 'Warm real Cargo fixture, identical two selected 450ms integration suites. Serial versus two suite workers; not a full-suite or compiler-throughput benchmark.',
    serialMs, parallelMs,
  }, null, 2) + '\n');
  console.log('Selected Cargo fixture: serial ' + serialMs + 'ms; parallel ' + parallelMs + 'ms; evidence: ' + join(f.root, 'selected-benchmark.json'));
});

test('real Cargo discovery includes library, integration and documentation tests', {
  skip: !existsSync(join(homedir(), '.cargo/bin/cargo')),
}, async () => {
  const f = fixture([]);
  f.cargo = join(homedir(), '.cargo/bin/cargo');
  mkdirSync(join(f.root, 'crate/src'));
  mkdirSync(join(f.root, 'crate/tests'));
  writeFileSync(f.manifest, '[package]\nname = "jait-pipeline-fixture"\nversion = "0.1.0"\nedition = "2024"\n');
  writeFileSync(join(f.root, 'crate/Cargo.lock'), 'version = 4\n[[package]]\nname = "jait-pipeline-fixture"\nversion = "0.1.0"\n');
  writeFileSync(join(f.root, 'crate/src/lib.rs'), [
    '/// ```',
    '/// assert_eq!(jait_pipeline_fixture::two(), 2);',
    '/// ```',
    'pub fn two() -> u8 { 2 }',
    '#[test] fn library() { assert_eq!(two(), 2); }',
  ].join('\n'));
  for (const name of ['first', 'second']) writeFileSync(join(f.root, 'crate/tests/' + name + '.rs'),
    '#[test] fn isolated() { assert!(std::path::Path::new("Cargo.toml").exists()); std::thread::sleep(std::time::Duration::from_millis(350)); }');
  const run = async workers => {
    const started = Date.now();
    assert.equal(await parallelContracts({ ...f, workers, env: { ...process.env, CARGO_NET_OFFLINE: 'true' } }), true);
    return Date.now() - started;
  };
  await run(2); // Warm the exact same compilation cache for both measurements.
  const serialMs = await run(1);
  const parallelMs = await run(2);
  const evidence = readdirSync(f.reportRoot).filter(name => name.startsWith('run-')).map(name => join(f.reportRoot, name));
  for (const directory of evidence) {
    const result = JSON.parse(readFileSync(join(directory, 'report.json'), 'utf8'));
    assert.equal(result.discovered, 3);
    assert.equal(result.completed, 3);
    assert.equal(result.passed, true);
    assert.ok(existsSync(join(directory, 'doctests.log')));
    assert.match(readFileSync(join(directory, 'doctests.log'), 'utf8'), /1 passed/);
  }
  writeFileSync(join(f.root, 'benchmark.json'), JSON.stringify({
    scope: 'Controlled Rust fixture; two 350ms integration suites plus library/docs. Not a full deployment timing.',
    serialMs, parallelMs,
  }, null, 2) + '\n');
  console.log('Controlled Rust fixture: serial ' + serialMs + 'ms; parallel ' + parallelMs + 'ms; evidence: ' + join(f.root, 'benchmark.json'));
});

test('real Cargo scheduling learns the long tail without adding workers or dropping tests', {
  skip: !existsSync(join(homedir(), '.cargo/bin/cargo')),
}, async () => {
  const f = fixture([]);
  const cargo = join(homedir(), '.cargo/bin/cargo');
  // Cargo can emit warm artifacts in any order. Fix only discovery order so
  // both measurements exercise the same known long-tail input and real binaries.
  f.cargo = join(f.root, 'ordered-cargo.mjs');
  writeFileSync(f.cargo, `#!/usr/bin/env node
    import { spawnSync } from 'node:child_process';
    const result = spawnSync(${JSON.stringify(cargo)}, process.argv.slice(2), { encoding: 'utf8' });
    if (result.error) throw result.error;
    process.stderr.write(result.stderr);
    const events = result.stdout.trim().split('\\n').filter(Boolean).map(JSON.parse);
    events.sort((a, b) => (a.target?.name ?? '').localeCompare(b.target?.name ?? ''));
    for (const event of events) console.log(JSON.stringify(event));
    process.exitCode = result.status ?? 1;
  `, { mode: 0o755 });
  mkdirSync(join(f.root, 'crate/tests'));
  writeFileSync(f.manifest, '[package]\nname = "jait-schedule-fixture"\nversion = "0.1.0"\nedition = "2024"\n');
  writeFileSync(join(f.root, 'crate/Cargo.lock'), 'version = 4\n[[package]]\nname = "jait-schedule-fixture"\nversion = "0.1.0"\n');
  for (const [name, milliseconds] of [['first', 450], ['second', 450], ['third_slow', 1350]]) {
    writeFileSync(join(f.root, 'crate/tests/' + name + '.rs'), `
      #[test] fn isolated() {
        use std::{fs::OpenOptions, io::Write};
        let mut events = OpenOptions::new().create(true).append(true)
          .open(std::env::var("FIXTURE").unwrap() + "/events").unwrap();
        writeln!(events, "${name}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(${milliseconds}));
      }
    `);
  }
  const run = async () => {
    writeFileSync(join(f.root, 'events'), '');
    const started = Date.now();
    assert.equal(await parallelContracts({
      ...f, workers: 2, env: { ...process.env, FIXTURE: f.root, CARGO_NET_OFFLINE: 'true' },
    }), true);
    return { ms: Date.now() - started, starts: readFileSync(join(f.root, 'events'), 'utf8').trim().split('\n') };
  };
  await run();
  rmSync(join(f.reportRoot, 'suite-timings.json'), { force: true });
  const discoveryOrder = await run();
  const learnedOrder = await run();
  assert.equal(discoveryOrder.starts.at(-1), 'third_slow');
  assert.equal(learnedOrder.starts[0], 'third_slow');
  assert.deepEqual([...learnedOrder.starts].sort(), ['first', 'second', 'third_slow']);
  const runs = readdirSync(f.reportRoot).filter(name => name.startsWith('run-'));
  for (const name of runs) {
    const value = JSON.parse(readFileSync(join(f.reportRoot, name, 'report.json'), 'utf8'));
    assert.equal(value.discovered, 3);
    assert.equal(value.completed, 3);
    assert.equal(value.passed, true);
    assert.equal(value.workers, 2);
  }
  writeFileSync(join(f.root, 'scheduling-benchmark.json'), JSON.stringify({
    scope: 'Warm real Cargo fixture with controlled artifact order: three integration suites (450ms, 450ms, 1350ms), two workers in both runs. Only artifact order is fixed to reproduce a long tail; all compilation and test execution are real. Not a full-suite or compiler-throughput benchmark.',
    discoveryOrder, learnedOrder,
  }, null, 2) + '\n');
  console.log('Controlled Cargo scheduling: discovery ' + discoveryOrder.ms + 'ms; learned ' + learnedOrder.ms + 'ms; evidence: ' + join(f.root, 'scheduling-benchmark.json'));
});

test('documentation tests follow successful library tests', async () => {
  const f = fixture([markerBody(0)]);
  let source = readFileSync(f.cargo, 'utf8').replace('"kind":["test"]', '"kind":["lib"]');
  writeFileSync(f.cargo, source, { mode: 0o755 });
  assert.equal(await parallelContracts({ ...f, env: { ...process.env, FIXTURE: f.root } }), true);
  const commands = readFileSync(join(f.root, 'builds'), 'utf8').trim().split('\n').map(JSON.parse);
  assert.equal(commands.length, 2);
  assert.ok(commands[1].includes('--doc'));
});

test('contract CLI rejects an incompatible explicit reference runtime before compilation', () => {
  const f = fixture([markerBody(0)]);
  const result = spawnSync(process.execPath, [fileURLToPath(new URL('../../../tests/contract/run.mjs', import.meta.url)), 'test'], {
    cwd: f.root,
    env: { ...process.env, CARGO: f.cargo, FIXTURE: f.root, JAIT_CONTRACT_BUN: process.execPath },
    encoding: 'utf8', timeout: 10000,
  });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Contract tests require Bun 1\.4\.0/);
  assert.doesNotMatch(result.stderr, /Compiling all test targets/);
});
