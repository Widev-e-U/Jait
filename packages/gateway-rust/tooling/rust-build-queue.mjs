import { spawn, spawnSync } from 'node:child_process';
import { accessSync, constants, existsSync, lstatSync, realpathSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { evidenceDirectory } from './run-evidence.mjs';

// A frozen tree has no .git of its own. Its caller supplies the owning checkout.
export function ownerCheckout(root, env = process.env) {
  const checkout = env.JAIT_RUST_BUILD_QUEUE_ROOT ? realpathSync(env.JAIT_RUST_BUILD_QUEUE_ROOT) : resolve(root);
  const git = existsSync(join(checkout, '.git'))
    ? spawnSync('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], { cwd: checkout, encoding: 'utf8' })
    : null;
  const common = git?.status === 0 ? git.stdout.trim() : '';
  return basename(common) === '.git' ? dirname(realpathSync(common)) : checkout;
}

const queueDirectory = (root, env) => evidenceDirectory(ownerCheckout(root, env), '');

export function holdsRustBuildQueue(root, env = process.env) {
  return process.platform !== 'linux' || env.JAIT_RUST_BUILD_QUEUE_HELD === join(queueDirectory(root, env), 'build-queue.lock');
}

function deadlineSeconds(env, key, maximum) {
  const value = env[key] ?? String(maximum);
  if (!/^[1-9]\d*$/.test(value) || Number(value) > maximum) {
    throw new Error(`${key} must be a whole number from 1 to ${maximum} seconds`);
  }
  return value;
}

// This queue serializes the runners' commands. rustc-queue.sh also admits one jait_gateway compile at a
// time against builds that bypass the runners (direct Cargo gates, other worktrees and target directories).
// Frozen copies lose the executable bit, so prefer the owning checkout's wrapper.
export function rustcQueueEnv(root, env = process.env) {
  if (process.platform !== 'linux' || env.CARGO_BUILD_RUSTC_WRAPPER) return {};
  for (const checkout of new Set([ownerCheckout(root, env), resolve(root)])) {
    const wrapper = join(checkout, 'packages/gateway-rust/tooling/rustc-queue.sh');
    try {
      accessSync(wrapper, constants.X_OK);
      // The retention helper may already have set this exact guard. A different
      // wrapper must stay untouched and keep full command admission.
      if (!lstatSync(wrapper).isFile()) return {};
      if (env.RUSTC_WRAPPER && env.RUSTC_WRAPPER !== wrapper) return {};
      return { RUSTC_WRAPPER: wrapper };
    } catch {}
  }
  return {};
}

const announceAdmission = `
export JAIT_RUST_BUILD_QUEUE_HELD="$1"
started=$2
limit=$3
shift 3
now=$(date +%s%3N)
printf '[rust queue] acquired after %s ms (command deadline %ss)\\n' "$((now - started))" "$limit" >&2
exec timeout --verbose --signal=KILL "$limit"s "$@"
`;

// flock execs the job in place. The kernel releases the lock on exit even if
// the terminal wrapper disappears before it can record the result.
export function rustBuildCommand(root, program, args, env = process.env, scope = true) {
  if (process.platform !== 'linux') return { program, args };
  // Only these runners use dedicated targets. Serialize writers to each target
  // without making unrelated commands wait for gateway binaries.
  const independent = ['contract-audit', 'provider-tests', 'execution-tests', 'library-tests'];
  const lockName = independent.includes(scope) ? `${scope}.lock` : 'build-queue.lock';
  const lock = join(queueDirectory(root, env), lockName);
  // Some contract suites invoke the native build runner while Cargo waits for them.
  if (env.JAIT_RUST_BUILD_QUEUE_HELD === lock) return { program, args };
  const file = lstatSync(lock, { throwIfNoEntry: false });
  if (file && !file.isFile()) throw new Error('Rust build queue lock must be a regular file');
  const wait = deadlineSeconds(env, 'JAIT_RUST_QUEUE_WAIT_SECONDS', 900);
  const limit = deadlineSeconds(env, 'JAIT_RUST_COMMAND_TIMEOUT_SECONDS', 3600);
  console.error(`[rust queue] waiting up to ${wait}s for ${lock} (exit 75 if still busy)`);
  return {
    program: 'flock',
    args: ['--exclusive', '--no-fork', '--timeout', wait, '--conflict-exit-code', '75',
      lock, 'sh', '-c', announceAdmission, 'jait-rust-build', lock, String(Date.now()), limit, program, ...args],
  };
}

// 'compile-only' is for check/clippy: they do not replace the binaries held by
// running tests. Only bypass command admission when our compiler guard is active.
export function spawnRustCommand(root, program, args, options, queued = true) {
  const base = options.env ?? process.env;
  const wrapper = rustcQueueEnv(root, base);
  const env = { ...base, ...wrapper };
  const compileOnly = queued === 'compile-only' && wrapper.RUSTC_WRAPPER && base.JAIT_RUSTC_QUEUE !== 'off';
  const invocation = compileOnly
    ? { program: 'timeout', args: ['--verbose', '--signal=KILL', `${deadlineSeconds(env, 'JAIT_RUST_COMMAND_TIMEOUT_SECONDS', 3600)}s`, program, ...args] }
    : queued ? rustBuildCommand(root, program, args, env, queued) : { program, args };
  return spawn(invocation.program, invocation.args, { ...options, env });
}
