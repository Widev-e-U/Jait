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
// A ticket follows the same PID through exec. Linux start ticks distinguish
// a dead waiter from a reused PID. Never publish raw argv or environment.
const tickets = String.raw`
import fcntl, os, signal, sys, time
def identity(pid):
    try:
        with open('/proc/%d/stat' % pid) as f:
            fields = f.read().rsplit(')', 1)[1].split()
            return int(fields[19]) if fields[0] != 'Z' else None
    except (FileNotFoundError, ProcessLookupError):
        return None

def jobs(lock, clean=False):
    prefix = os.path.basename(lock) + '.job.'
    directory = os.path.dirname(lock)
    for name in os.listdir(directory):
        if not name.startswith(prefix):
            continue
        try:
            queued, pid, ticks, kind, started = name[len(prefix):].split('.')
            queued, pid, ticks, started = map(int, (queued, pid, ticks, started))
        except ValueError:
            continue
        if not kind.isascii() or not kind.replace('-', '').isalpha():
            continue
        path = os.path.join(directory, name)
        if identity(pid) == ticks:
            yield queued, pid, kind, started, path
        elif clean:
            try:
                os.unlink(path)
            except FileNotFoundError:
                pass
`;

export function queueStatus(root, env = process.env) {
  if (process.platform !== 'linux' || !existsSync('/usr/bin/python3')) {
    throw Error('Queue inspection requires Linux and /usr/bin/python3');
  }
  const result = spawnSync('/usr/bin/python3', ['-I', '-S', '-c', tickets + String.raw`
import json
now = time.monotonic_ns()
rows = []
# Include pre-upgrade processes and the separate heavy compiler guard.
# Kernel locks give us process age, but no historical admission timestamp.
with open('/proc/locks') as f:
    locks = [line.split() for line in f if 'FLOCK' in line]
for name in os.listdir(sys.argv[1]):
    if name not in ('build-queue.lock', 'rustc-heavy.lock', 'contract-audit.lock',
                    'provider-tests.lock', 'execution-tests.lock', 'library-tests.lock'):
        continue
    path = os.path.join(sys.argv[1], name)
    try:
        info = os.lstat(path)
    except FileNotFoundError:
        continue
    device = '%02x:%02x:%d' % (os.major(info.st_dev), os.minor(info.st_dev), info.st_ino)
    owners = {int(line[-4]): 'waiting' if '->' in line else 'running'
              for line in locks if line[-3] == device}
    for queued, pid, kind, started, _ in jobs(path):
        if started and owners.get(pid) != 'running':
            continue
        owners.pop(pid, None)
        rows.append(dict(queue=name[:-5], pid=pid, job=kind,
            state='running' if started else 'waiting',
            waitSeconds=round(((started or now)-queued)/1e9, 1),
            runSeconds=round((now-started)/1e9, 1) if started else 0))
    for pid, state in owners.items():
        ticks = identity(pid)
        if ticks is None:
            continue
        age = round(time.clock_gettime(time.CLOCK_BOOTTIME)-ticks/os.sysconf('SC_CLK_TCK'), 1)
        kind = 'compiler' if name == 'rustc-heavy.lock' else 'legacy'
        rows.append(dict(queue=name[:-5], pid=pid, job=kind, state=state,
            waitSeconds=None, runSeconds=None, processSeconds=age))
print(json.dumps(rows))
`, queueDirectory(root, env)], { encoding: 'utf8' });
  if (result.status !== 0) throw Error(result.stderr || 'Cannot inspect Rust queue');
  return JSON.parse(result.stdout).sort((a, b) => a.state.localeCompare(b.state) || b.waitSeconds - a.waitSeconds);
}

const progressAdmission = tickets + String.raw`
lock, interval, cap, release, kind, *command = sys.argv[1:]
fd = os.open(lock, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
pid = os.getpid()
ticket = '%s.job.%d.%d.%d.%s.' % (lock, time.monotonic_ns(), pid, identity(pid), kind)
os.close(os.open(ticket+'0', os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600))

def admit():
    # Elect under the existing exclusive lock so older clients remain safe.
    # After a deployment, give the oldest ordinary waiter the next turn.
    fcntl.flock(fd, fcntl.LOCK_EX)
    waiting = sorted(job for job in jobs(lock, True) if not job[3])
    prefer_deploy = os.pread(fd, 1, 0) != b'D'
    winner = next((job for job in waiting if (job[2]=='deploy') == prefer_deploy), waiting[0])
    if winner[1] == pid:
        return True
    fcntl.flock(fd, fcntl.LOCK_UN)
    return False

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
        while not admit():
            time.sleep(0.05)
        break
    except TimeoutError:
        current = os.fstat(fd).st_mtime_ns
        if current == stamp or time.monotonic() >= end:
            sys.exit(75)
        stamp = current
        print('[rust queue] another job was admitted, extending wait', file=sys.stderr)
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
os.rename(ticket+'0', ticket+str(time.monotonic_ns()))
os.pwrite(fd, b'D' if kind == 'deploy' else b'B', 0)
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
  const kind = scope === 'deploy' ? 'deploy'
    : scope === 'translated-report' ? 'translated-report'
    : args[0]?.endsWith?.('/isolated-lib.mjs') ? 'test-build'
    : ['build', 'test', 'check', 'clippy'].includes(args[0]) ? args[0] : 'worker';
  const progress = existsSync('/usr/bin/python3');
  const cap = progress && env.JAIT_RUST_QUEUE_WAIT_SECONDS === undefined ? '1800' : wait;
  console.error(`[rust queue] waiting up to ${cap}s for ${lock} (${wait}s per interval, exit 75 if still busy)`);
  if (progress) return {
    program: '/usr/bin/python3',
    args: ['-I', '-S', '-c', progressAdmission, lock, wait, cap,
      scope === 'translated-report' ? scope : '-', kind, ...command],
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
