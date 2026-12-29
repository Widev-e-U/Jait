// Focused development checks only. The existing runners own queue admission,
// separate warm targets and evidence. The full native gate is independent.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createInterface } from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';

const contracts = new Map([
  ['--recovery', {
    target: 'gateway_rust_chat_sessions',
    cases: [
      'recovery::disconnected_turn_replays_and_survives_restart_once',
      'recovery::abrupt_restart_resumes_active_chats',
      // The graceful redeploy fixture uses #[cfg(unix)].
      ...(process.platform === 'win32' ? [] : ['recovery::graceful_redeploy_resumes_active_chats_without_restarting_stopped_chat']),
    ],
  }],
  ['--steering', {
    target: 'gateway_rust_thread_turns',
    cases: ['thread_steer_replaces_a_turn_waiting_for_consent_through_the_binary'],
  }],
]);

function plan(args) {
  const filters = new Set();
  const suites = new Set();
  const usage = 'Expected --lib <filter> (repeatable), --recovery or --steering';
  if (!args.length) throw new Error(usage);
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--lib') {
      const filter = args[++i];
      if (!filter || !/^[\w:]+$/.test(filter)) throw new Error(usage);
      filters.add(filter);
    } else if (contracts.has(args[i])) {
      suites.add(contracts.get(args[i]));
    } else throw new Error(usage);
  }
  const steps = [];
  if (filters.size) steps.push({
    args: ['packages/gateway-rust/run.mjs', 'test', '-p', 'jait-gateway', '--lib', '--', ...filters],
    expected: [...filters], exact: false, targets: 1,
  });
  if (suites.size) {
    const expected = [...suites].flatMap(suite => suite.cases);
    const targets = [...suites].flatMap(suite => ['--test', suite.target]);
    steps.push({
      args: ['tests/contract/run.mjs', 'test', ...targets, '--', '--exact', ...expected],
      expected, exact: true, targets: suites.size,
    });
  }
  return steps;
}

async function run(args, onLine) {
  const child = spawn(process.execPath, args, {
    cwd: fileURLToPath(new URL('../../../', import.meta.url)), stdio: ['ignore', 'pipe', 'inherit'],
  });
  let interrupted = false;
  const stop = signal => { interrupted = true; child.kill(signal); };
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, stop);
  try {
    createInterface({ input: child.stdout, crlfDelay: Infinity }).on('line', onLine);
    child.stdout.pipe(process.stdout, { end: false });
    const [exit] = await once(child, 'close');
    return interrupted ? 1 : exit;
  } finally {
    for (const signal of ['SIGINT', 'SIGTERM']) process.off(signal, stop);
  }
}

export async function verifyBatch(args, execute = run) {
  for (const step of plan(args)) {
    const missing = new Set(step.expected);
    let completed = 0;
    const exit = await execute(step.args, line => {
      const name = /^test ([\w:]+) \.\.\. ok$/.exec(line)?.[1];
      if (name) {
        for (const filter of missing) {
          if (step.exact ? name === filter : name.includes(filter)) missing.delete(filter);
        }
      }
      if (/^test result: ok\. [1-9]\d* passed; 0 failed;/.test(line)) completed++;
    });
    if (exit !== 0) throw new Error(`${step.args[0]} failed (${exit ?? 'cancelled'})`);
    if (missing.size) throw new Error('Missing passing tests for: ' + [...missing].join(', '));
    if (completed !== step.targets) throw new Error(`Expected ${step.targets} nonempty test suites, saw ${completed}`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { await verifyBatch(process.argv.slice(2)); }
  catch (error) { console.error('[rust batch] ' + error.message); process.exitCode = 1; }
}
