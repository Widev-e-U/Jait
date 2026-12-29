// Compile once, then run isolated Rust test executables with a bounded worker pool.
import { spawn } from 'node:child_process';
import { closeSync, createWriteStream, fstatSync, mkdirSync, mkdtempSync, openSync, readFileSync, readSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { performance } from 'node:perf_hooks';
import { setTimeout as delay } from 'node:timers/promises';
import { writeEvidence } from './run-evidence.mjs';

export function failureLogTail(log) {
  const fd = openSync(log, 'r');
  try {
    const size = fstatSync(fd).size;
    // Four bytes per UTF-16 unit leaves enough decoded prefix to discard any
    // partial UTF-8 code point at the read boundary before taking the exact tail.
    const buffer = Buffer.alloc(Math.min(size, 8000 * 4));
    let offset = 0;
    while (offset < buffer.length) {
      const read = readSync(fd, buffer, offset, buffer.length - offset, size - buffer.length + offset);
      if (read === 0) break;
      offset += read;
    }
    return buffer.toString('utf8', 0, offset).slice(-8000);
  } finally { closeSync(fd); }
}

function groupSignal(child, signal) {
  try {
    if (process.platform === 'win32') child.kill(signal);
    else process.kill(-child.pid, signal);
  } catch (error) {
    if (error.code !== 'ESRCH') throw error;
  }
}
function groupExists(child) {
  if (process.platform === 'win32') return false;
  try { process.kill(-child.pid, 0); return true; } catch { return false; }
}
async function waitForGroupExit(child, timeoutMs) {
  const deadline = performance.now() + timeoutMs;
  while (groupExists(child)) {
    const remaining = deadline - performance.now();
    if (remaining <= 0) return false;
    await delay(Math.min(20, remaining));
  }
  return true;
}
async function drain(child) {
  if (!groupExists(child)) return;
  groupSignal(child, 'SIGTERM');
  if (await waitForGroupExit(child, 300)) return;
  groupSignal(child, 'SIGKILL');
  await waitForGroupExit(child, 1000);
}

/** Each child owns a process group; abort also reaches signal-resistant descendants. */
export async function execute(program, args, { cwd, env, log, signal, onLine, onFailure }) {
  if (signal.aborted) return { code: null, cancelled: true };
  writeFileSync(log, '', { mode: 0o600 });
  const fd = openSync(log, 'a');
  let child;
  try {
    child = spawn(program, args, {
      cwd, env, detached: process.platform !== 'win32',
      stdio: ['ignore', onLine ? 'pipe' : fd, fd],
    });
  } finally { closeSync(fd); }
  let buffer = '';
  const output = onLine ? createWriteStream(log, { flags: 'a' }) : null;
  child.stdout?.setEncoding('utf8');
  child.stdout?.on('data', chunk => {
    output.write(chunk);
    buffer += chunk.toString();
    let end;
    while ((end = buffer.indexOf('\n')) >= 0) {
      onLine(buffer.slice(0, end));
      buffer = buffer.slice(end + 1);
    }
  });
  let escalation;
  const abort = () => {
    if (!child.pid) return;
    groupSignal(child, 'SIGTERM');
    escalation ??= setTimeout(() => groupSignal(child, 'SIGKILL'), 400);
  };
  signal.addEventListener('abort', abort, { once: true });
  if (signal.aborted) abort();
  try {
    const result = await new Promise(resolve => {
      child.once('error', error => {
        const cancelled = signal.aborted;
        if (!cancelled) onFailure?.();
        resolve({ code: null, error: error.message, cancelled });
      });
      child.once('close', (code, exitSignal) => {
        const cancelled = signal.aborted;
        if (code !== 0 && !cancelled) onFailure?.();
        resolve({ code, signal: exitSignal, cancelled });
      });
    });
    if (buffer) onLine?.(buffer);
    return result;
  } finally {
    signal.removeEventListener('abort', abort);
    clearTimeout(escalation);
    await drain(child);
    if (output) await new Promise(resolve => output.end(resolve));
  }
}

function testArtifacts(line, suites) {
  const event = JSON.parse(line);
  if (event.reason === 'compiler-artifact' && event.profile?.test && event.executable) {
    if (!suites.some(suite => suite.executable === event.executable)) {
      suites.push({ name: event.target.name, executable: event.executable, kind: event.target.kind });
    }
  }
  if (event.reason === 'compiler-message' && event.message?.rendered) {
    process.stderr.write(event.message.rendered);
  }
}

const timingKey = suite => JSON.stringify([suite.name, suite.kind]);

function suiteTimings(path, manifest, target) {
  let value;
  try { value = JSON.parse(readFileSync(path, 'utf8')); }
  catch (error) {
    if (error.code !== 'ENOENT') console.error('[contracts] Ignoring unreadable scheduling hints: ' + error.message);
    return {};
  }
  if (value?.format !== 1 || value.manifest !== manifest || value.target !== target
    || !value.suites || typeof value.suites !== 'object' || Array.isArray(value.suites)
    || Object.values(value.suites).some(duration => !Number.isFinite(duration) || duration < 0)) {
    console.error('[contracts] Ignoring incompatible scheduling hints: ' + path);
    return {};
  }
  return value.suites;
}

/** Discover every executable for the requested targets from Cargo's --no-run stream. */
export async function compileContractSuites({ cargo, manifest, root, env, testTargets, directory, signal }) {
  const suites = [];
  console.error('[contracts] Compiling ' + (testTargets.length ? 'selected' : 'all') + ' test targets once; log: ' + join(directory, 'build.log'));
  let discoveryError;
  const build = await execute(cargo, [
    'test', '--locked', '--manifest-path', manifest,
    ...testTargets.flatMap(name => ['--test', name]), '--no-run', '--message-format=json',
  ], {
    cwd: root, env, log: join(directory, 'build.log'),
    signal, onLine: line => {
      try { testArtifacts(line, suites); } catch (error) { discoveryError ??= error.message; }
    },
  });
  if (build.code !== 0 || build.cancelled) throw new Error('Contract compilation failed; see ' + join(directory, 'build.log'));
  if (discoveryError) throw new Error('Malformed Cargo artifact stream: ' + discoveryError);
  if (!suites.length) throw new Error('Cargo emitted no test executables; refusing an empty passing run');
  if (testTargets.length) {
    const requested = new Set(testTargets);
    for (const suite of suites) {
      if (!Array.isArray(suite.kind) || !suite.kind.includes('test') || !requested.delete(suite.name)) {
        throw new Error('Unexpected or duplicate contract test executable: ' + suite.name);
      }
    }
    if (requested.size) throw new Error('Missing contract test executables: ' + [...requested].join(', '));
  }
  return suites;
}

export async function parallelContracts({
  cargo, manifest, target, root, env = process.env, workers = 3, testThreads = 4, testTargets = [], testArguments = [],
  signal, reportRoot = join(root, '.jait/artifacts/contract-parallel'),
}) {
  if (!Number.isInteger(workers) || workers < 1 || workers > 16) throw new Error('Expected 1–16 suite workers');
  if (!Number.isInteger(testThreads) || testThreads < 1 || testThreads > 4) throw new Error('Expected 1–4 test threads per ordinary suite');
  if (!Array.isArray(testTargets) || testTargets.some(name => typeof name !== 'string' || !name || name.startsWith('-'))) {
    throw new Error('Expected test target names');
  }
  if (!Array.isArray(testArguments) || (testArguments.length && (!testTargets.length || testArguments.length > 2
    || typeof testArguments[0] !== 'string' || !testArguments[0] || testArguments[0].startsWith('-')
    || (testArguments.length === 2 && testArguments[1] !== '--exact')))) {
    throw new Error('Expected one test filter with optional --exact and named test targets');
  }
  mkdirSync(reportRoot, { recursive: true });
  const directory = mkdtempSync(join(reportRoot, 'run-'));
  const controller = new AbortController();
  const interrupted = () => controller.abort(signal?.reason ?? new Error('Contract run interrupted'));
  signal?.addEventListener('abort', interrupted, { once: true });
  if (signal?.aborted) interrupted();
  const childEnv = { ...env, CARGO_TARGET_DIR: target, CARGO_BUILD_JOBS: env.CARGO_BUILD_JOBS ?? env.JAIT_BUILD_JOBS ?? '2', RUST_TEST_THREADS: String(testThreads) };
  let suites = [];
  const results = [];
  let passed = false;
  const started = Date.now();
  try {
    suites = await compileContractSuites({ cargo, manifest, root, env: childEnv, testTargets, directory, signal: controller.signal });
    const timings = suiteTimings(join(reportRoot, 'suite-timings.json'), manifest, target);
    // Start the expensive translated/source-review targets early to shorten the critical path.
    const priority = suite => ['tail_static', 'source_review'].indexOf(suite.name);
    const queue = suites.map((suite, index) => ({ ...suite, index })).sort((a, b) => {
      const rank = s => priority(s) < 0 ? 2 : priority(s);
      return rank(a) - rank(b)
        || (timings[timingKey(b)] ?? 0) - (timings[timingKey(a)] ?? 0)
        || a.index - b.index;
    });
    console.error('[contracts] Running ' + suites.length + ' test executables with ' + workers + ' workers, ' + testThreads + ' threads per ordinary suite; 8 for translated tests');
    if (testArguments.length) console.error('[contracts] Filtering test cases: ' + JSON.stringify(testArguments));
    const work = async () => {
      while (queue.length && !controller.signal.aborted) {
        const suite = queue.shift();
        const log = join(directory, suite.index + '-' + suite.name.replace(/[^a-zA-Z0-9_-]/g, '_') + '.log');
        console.error('[contracts] Starting ' + suite.name + '; log: ' + log);
        const begin = Date.now();
        const result = await execute(suite.executable, testArguments, {
          cwd: dirname(manifest), env: { ...childEnv, RUST_TEST_THREADS: String(suite.name === 'tail_static' ? 8 : suite.name === 'source_review' ? 1 : testThreads), JAIT_SOURCE_REVIEW_WORKERS: childEnv.JAIT_SOURCE_REVIEW_WORKERS ?? String(testThreads) }, log, signal: controller.signal,
          onFailure: () => controller.abort(new Error('Contract suite failed: ' + suite.name)),
        });
        results.push({ name: suite.name, index: suite.index, log, ...result, durationMs: Date.now() - begin });
        console.error('[contracts] ' + suite.name + ': ' + (result.code === 0 && !result.cancelled ? 'passed' : 'failed/cancelled') + ' (' + (Date.now() - begin) + 'ms)');
        if (result.code !== 0 && !result.cancelled) {
          console.error(failureLogTail(log));
          controller.abort(new Error('Contract suite failed: ' + suite.name));
        }
      }
    };
    const outcomes = await Promise.allSettled(Array.from({ length: workers }, async () => {
      try { await work(); }
      catch (error) { controller.abort(error); throw error; }
    }));
    const rejected = outcomes.find(outcome => outcome.status === 'rejected');
    if (rejected) throw rejected.reason;
    passed = !controller.signal.aborted && results.length === suites.length && results.every(result => result.code === 0);
    // Cargo's default test command also runs documentation tests when the package has a library.
    if (passed && !testTargets.length && suites.some(suite => suite.kind.includes('lib'))) {
      const docs = await execute(cargo, ['test', '--locked', '--manifest-path', manifest, '--doc'], {
        cwd: root, env: childEnv, log: join(directory, 'doctests.log'), signal: controller.signal,
      });
      passed = docs.code === 0 && !docs.cancelled;
    }
    if (passed && !testArguments.length) {
      try {
        writeEvidence(join(reportRoot, 'suite-timings.json'), {
          format: 1, manifest, target,
          suites: {
            ...(testTargets.length ? timings : {}),
            ...Object.fromEntries(results.map(result => [timingKey(suites[result.index]), result.durationMs])),
          },
        });
      } catch (error) {
        console.error('[contracts] Could not save scheduling hints: ' + error.message);
      }
    }
    return passed;
  } finally {
    signal?.removeEventListener('abort', interrupted);
    writeFileSync(join(directory, 'report.json'), JSON.stringify({
      passed, workers, testThreads, testTargets, testArguments, buildJobs: childEnv.CARGO_BUILD_JOBS, durationMs: Date.now() - started,
      discovered: suites.length, completed: results.length, results: results.sort((a, b) => a.index - b.index),
    }, null, 2) + '\n', { mode: 0o600 });
    console.error('[contracts] ' + (passed ? 'Passed' : 'Failed') + '; report: ' + join(directory, 'report.json'));
  }
}
