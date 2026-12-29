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

// Keep the same PID through admission and timeout so cancelling a waiter never
// leaves an orphan. A new admission updates mtime on the locked inode. Only
// extend a default wait when another command actually got through.
const progressAdmission = String.raw`
import fcntl, os, signal, sys, time
lock, interval, cap, release, *command = sys.argv[1:]
fd = os.open(lock, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
def expired(*_):
    raise TimeoutError
signal.signal(signal.SIGALRM, expired)
end = time.monotonic() + int(cap)
stamp = os.fstat(fd).st_mtime_ns
while True:
    remaining = end - time.monotonic()
    if remaining <= 0:
        sys.exit(75)
    signal.setitimer(signal.ITIMER_REAL, min(int(interval), remaining))
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        break
    except TimeoutError:
        current = os.fstat(fd).st_mtime_ns
        if current == stamp or time.monotonic() >= end:
            sys.exit(75)
        stamp = current
        print('[rust queue] another job was admitted, extending wait', file=sys.stderr)
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
os.utime(fd)
os.set_inheritable(fd, True)
if release == 'translated-report':
    os.environ['JAIT_TRANSLATED_LOCK_FD'] = str(fd)
os.execvp(command[0], command)
`;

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
  const command = ['sh', '-c', announceAdmission, 'jait-rust-build', lock, String(Date.now()), limit, program, ...args];
  const progress = existsSync('/usr/bin/python3');
  const cap = progress && env.JAIT_RUST_QUEUE_WAIT_SECONDS === undefined ? '1800' : wait;
  console.error(`[rust queue] waiting up to ${cap}s for ${lock} (${wait}s per interval, exit 75 if still busy)`);
  if (progress) return {
    program: '/usr/bin/python3',
    args: ['-I', '-S', '-c', progressAdmission, lock, wait, cap,
      scope === 'translated-report' ? scope : '-', ...command],
  };
  return {
    program: 'flock',
    args: ['--exclusive', '--no-fork', '--timeout', wait, '--conflict-exit-code', '75', lock, ...command],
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
