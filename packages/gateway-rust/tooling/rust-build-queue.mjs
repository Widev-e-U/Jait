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

// This queue serializes the runners' commands. rustc-queue.sh also admits one jait_gateway compile at a
// time against builds that bypass the runners (direct Cargo gates, other worktrees and target directories).
// Frozen copies lose the executable bit, so prefer the owning checkout's wrapper.
export function rustcQueueEnv(root, env = process.env) {
  if (process.platform !== 'linux' || env.RUSTC_WRAPPER || env.CARGO_BUILD_RUSTC_WRAPPER) return {};
  for (const checkout of new Set([ownerCheckout(root, env), resolve(root)])) {
    const wrapper = join(checkout, 'packages/gateway-rust/tooling/rustc-queue.sh');
    try {
      accessSync(wrapper, constants.X_OK);
      return { RUSTC_WRAPPER: wrapper };
    } catch {}
  }
  return {};
}

const announceAdmission = `
export JAIT_RUST_BUILD_QUEUE_HELD="$1"
started=$2
shift 2
now=$(date +%s%3N)
printf '[rust queue] acquired after %s ms\\n' "$((now - started))" >&2
exec "$@"
`;

// flock execs the job in place. The kernel releases the lock on exit even if
// the terminal wrapper disappears before it can record the result.
export function rustBuildCommand(root, program, args, env = process.env) {
  if (process.platform !== 'linux') return { program, args };
  const lock = join(queueDirectory(root, env), 'build-queue.lock');
  // Some contract suites invoke the native build runner while Cargo waits for them.
  if (env.JAIT_RUST_BUILD_QUEUE_HELD === lock) return { program, args };
  const file = lstatSync(lock, { throwIfNoEntry: false });
  if (file && !file.isFile()) throw new Error('Rust build queue lock must be a regular file');
  console.error(`[rust queue] waiting for ${lock}`);
  return {
    program: 'flock',
    args: ['--exclusive', '--no-fork', lock, 'sh', '-c', announceAdmission,
      'jait-rust-build', lock, String(Date.now()), program, ...args],
  };
}

// 'compile-only' is for check/clippy: they do not replace the binaries held by
// running tests. Only bypass command admission when our compiler guard is active.
export function spawnRustCommand(root, program, args, options, queued = true) {
  const base = options.env ?? process.env;
  const wrapper = rustcQueueEnv(root, base);
  const env = { ...base, ...wrapper };
  const compileOnly = queued === 'compile-only' && wrapper.RUSTC_WRAPPER && base.JAIT_RUSTC_QUEUE !== 'off';
  const invocation = queued && !compileOnly ? rustBuildCommand(root, program, args, env) : { program, args };
  return spawn(invocation.program, invocation.args, { ...options, env });
}
