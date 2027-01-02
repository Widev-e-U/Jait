#!/usr/bin/env python3
"""Linux host retention for explicitly disposable output; report only by default."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import stat as statmod
import subprocess
import sys
import time
import uuid

ROOT = Path(__file__).resolve().parent.parent
# These producers create throwaway test fixtures, not review workspaces/reports.
LEGACY_SANDBOXES = {'rust-test-tmp': r'jait-[\w-]+',
                    'source-review-build-tests': r'roots-[\w-]+',
                    'parallel-contract-tests': r'run-[\w-]+'}
PRUNE = {'.git', 'node_modules', '.venv', 'venv', 'src', 'dist', 'web-dist',
         'deps', '.fingerprint', 'incremental', 'chrome-profile', 'apps',
         'packages', 'tests', 'scripts', 'ci', 'meeting-models', 'icons', 'matrix-cache'}
MAX_ENTRIES = 1_000_000


def format_bytes(value):
    value = float(value)
    for unit in ('B', 'KiB', 'MiB', 'GiB', 'TiB'):
        if abs(value) < 1024 or unit == 'TiB':
            return f'{value:.0f} {unit}' if unit == 'B' else f'{value:.1f} {unit}'
        value /= 1024


def measurement_total(entries):
    """Sum one tree's deduplicated regular-file measurements."""
    logical = 0
    allocated = 0
    for file_logical, file_allocated in entries.values():
        logical += file_logical
        allocated += file_allocated
    return logical, allocated


def walk(path):
    """Never traverse links/mounts; abort rather than delete after a partial scan."""
    device = path.stat().st_dev
    count = 0
    for directory, dirs, files in os.walk(path, followlinks=False, onerror=raise_error):
        base = Path(directory)
        if any(not (base / d).is_symlink() and (base / d).stat().st_dev != device for d in dirs):
            raise RuntimeError(f'mounted content: {base}')
        # os.walk lists links to directories in dirs. Keep protection markers
        # visible to both cleanup paths without descending into their targets.
        files.extend(d for d in dirs if d in ('.keep', '.git') and (base / d).is_symlink())
        dirs[:] = [d for d in dirs if not (base / d).is_symlink()]
        count += len(dirs) + len(files) + 1
        if count > MAX_ENTRIES:
            raise RuntimeError(f'scan limit exceeded: {path}')
        yield base, dirs, files


def raise_error(error):
    raise error


RUN_ID = re.compile(r'[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}')


def driver_candidates(root):
    # Match the exact sandbox layout from internal_driver.rs and migration_driver.rs.
    device = root.stat().st_dev
    for group in ('source-review', 'contracts'):
        parent = root / group
        if parent.is_symlink() or not parent.is_dir() or parent.stat().st_dev != device:
            continue
        for run in parent.iterdir():
            if (not RUN_ID.fullmatch(run.name) or run.is_symlink() or not run.is_dir()
                    or run.stat().st_dev != device or (run / '.keep').exists()):
                continue
            for child in run.iterdir():
                if (child.name.startswith('driver-') and RUN_ID.fullmatch(child.name[7:])
                        and not child.is_symlink() and child.is_dir() and child.stat().st_dev == device):
                    yield child


def driver_layout(path):
    files = {'input.json', 'output.json', 'stderr.log'}
    folders = {'home', 'tmp'}
    with os.scandir(path) as children:
        for entry in children:
            if entry.name in files and entry.is_file(follow_symlinks=False):
                files.remove(entry.name)
            elif entry.name in folders and entry.is_dir(follow_symlinks=False):
                folders.remove(entry.name)
            else:
                return False
    return not files and not folders


def candidates(root):
    yield from driver_candidates(root)
    disposable = root / 'disposable'
    if disposable.is_dir() and not disposable.is_symlink():
        for entry in disposable.iterdir():
            if entry.is_dir() and not entry.is_symlink():
                yield entry
    for group, pattern in LEGACY_SANDBOXES.items():
        parent = root / group
        if parent.is_dir() and not parent.is_symlink():
            for entry in parent.iterdir():
                if re.fullmatch(pattern, entry.name) and entry.is_dir() and not entry.is_symlink():
                    yield entry
    # Recognize the compiler's own metadata, not names containing "contracts".
    for base, dirs, files in walk(root):
        dirs[:] = [d for d in dirs if d not in PRUNE and d != 'disposable'
                   and not (base == root and d in LEGACY_SANDBOXES)
                   and not re.fullmatch(r'[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}', d)]
        # Source trees/fixture interiors are not generic cleanup search roots.
        # Inspect bounded review/cache nesting; new output uses disposable.
        relative = base.relative_to(root).parts
        depth_limit = 6 if relative and relative[0] == 'source-review-authoring' else 2
        if len(relative) >= depth_limit:
            dirs[:] = []
        if '.rustc_info.json' not in files or (base / '.rustc_info.json').is_symlink():
            dirs[:] = [d for d in dirs if d not in {'debug', 'release'}]
            continue
        try:
            info = json.loads((base / '.rustc_info.json').read_text())
        except (ValueError, OSError):
            continue
        if not isinstance(info, dict) or 'rustc_fingerprint' not in info:
            continue
        for profile in ('debug', 'release'):
            output = base / profile
            if (not output.is_symlink() and (output / '.cargo-lock').is_file()
                    and (output / 'deps').is_dir() and (output / '.fingerprint').is_dir()):
                yield output
                if profile in dirs:
                    dirs.remove(profile)


def user_manager(pid):
    # The user manager itself can be non-dumpable, including its exe link.
    result = subprocess.run(
        ['/usr/bin/systemctl', '--no-pager', 'show', f'user@{os.getuid()}.service',
         '--property=MainPID', '--value'], capture_output=True, timeout=5, check=True)
    return pid != '0' and result.stdout.strip() == pid.encode()


def is_system_service(proc):
    uid = os.getuid()
    scope = f'0::/user.slice/user-{uid}.slice/user@{uid}.service/'
    try:
        status = (proc / 'status').read_text().splitlines()
        parent = next(line.split()[1] for line in status if line.startswith('PPid:'))
        comm = (proc / 'comm').read_text().strip()
        group = (proc / 'cgroup').read_text().strip()
        if comm == 'systemd':
            return parent == '1' and group == scope + 'init.scope' and user_manager(proc.name)
        if comm in ('(sd-pam)', 'gpg-agent'):
            unit = 'init.scope' if comm == '(sd-pam)' else 'app.slice/gpg-agent.service'
            return group == scope + unit and user_manager(parent)
        if comm != 'zword-mcp' or group != scope + 'app.slice/jait-gateway.service':
            return False
        # Only the isolated child of the installed document server. Its parent
        # remains subject to full inspection, including inherited paths.
        server = proc.parent / parent
        binary = Path.home() / '.local/bin/zword-mcp'
        args = (proc / 'cmdline').read_bytes().rstrip(b'\0').split(b'\0')
        if (server.stat().st_uid != uid or (server / 'cgroup').read_text().strip() != group
                or (server / 'exe').resolve(strict=True) != binary.resolve(strict=True)
                or args[0] != os.fsencode(binary) or b'--worker-process' not in args):
            return False
        roots = {b'--store': 'store', b'--import-root': 'samples'}
        for flag, name in roots.items():
            expected = Path.home() / 'zword' / name
            if (args.count(flag) != 1 or args[args.index(flag) + 1] != os.fsencode(expected)
                    or expected.resolve(strict=True) != expected):
                return False
        return [arg for arg in args[1:] if b'/' in arg] == [
            os.fsencode(Path.home() / 'zword' / name) for name in roots.values()]
    except (OSError, StopIteration, IndexError, subprocess.SubprocessError):
        return False


def process_paths():
    """Fail closed if a live same-user process cannot be inspected."""
    paths = []
    uid = os.getuid()
    for proc in Path('/proc').iterdir():
        if not proc.name.isdigit() or int(proc.name) == os.getpid():
            continue
        try:
            if proc.stat().st_uid != uid:
                continue
            if any(line.startswith('State:') and line.split()[1] == 'Z'
                   for line in (proc / 'status').read_text().splitlines()):
                continue
            for link in ['cwd', 'exe']:
                try:
                    paths.append(Path(os.readlink(proc / link)))
                except FileNotFoundError:
                    pass  # zombies and exited processes
            for fd in (proc / 'fd').iterdir():
                try:
                    target = os.readlink(fd)
                    if target.startswith('/'):
                        paths.append(Path(target.removesuffix(' (deleted)')))
                except FileNotFoundError:
                    pass
            for field in ('cmdline', 'environ'):
                for token in (proc / field).read_bytes().split(b'\0'):
                    value = os.fsdecode(token).split('=', 1)[-1]
                    if field == 'environ' and os.pathsep in value:
                        for part in value.split(os.pathsep):
                            if part.startswith('/'):
                                paths.append(Path(part))
                    elif value.startswith('/'):
                        paths.append(Path(value))
        except FileNotFoundError:
            continue
        except PermissionError:
            if proc.exists() and not is_system_service(proc):
                raise RuntimeError(f'cannot inspect live process {proc.name}')
    # Cargo may be idle between subprocesses while holding a target root.
    for path in list(paths):
        if not path.is_absolute():
            continue
        try:
            if (path / '.rustc_info.json').is_file():
                paths.extend([path / 'debug', path / 'release'])
        except OSError:
            continue
    return {ancestor for ref in paths for ancestor in (ref, *ref.parents)}


# These packages ship .keep files in their immutable runtime distribution.
PACKAGE_PLACEHOLDERS = {
    'fast-json-stringify/test/fixtures', 're-resizable/lib',
    '@browserbasehq/sdk/src/lib', '@anthropic-ai/sdk/src/lib',
}


def package_placeholder(base, runtime):
    parts = base.relative_to(runtime).parts
    return (len(parts) > 4 and parts[:2] == ('node_modules', '.bun')
            and parts[3] == 'node_modules' and '/'.join(parts[4:]) in PACKAGE_PLACEHOLDERS)


def eligible(path, cutoff, active, bookkeeping=False, release=False):
    if path in active:
        return False, 'active process', None
    # Removing a file requires write/search access on its containing directory.
    # Check before rmtree can partially remove a mixed-owner build.
    if not os.access(path.parent, os.W_OK | os.X_OK):
        return False, 'unwritable parent', None
    entries = {}
    device = path.stat().st_dev
    for base, dirs, files in walk(path):
        if not os.access(base, os.W_OK | os.X_OK):
            return False, 'unwritable directory', None
        if ('.git' in dirs or '.git' in files or '.keep' in dirs
                or ('.keep' in files and not (release and package_placeholder(base, path)))):
            return False, 'source checkout or .keep', None
        # Creating the idle retention lock also changes its parent mtime.
        if bookkeeping and base == path:
            files.remove('.retention.lock')
            if not files and not dirs:
                return False, 'empty managed directory', None
        elif base.stat().st_mtime >= cutoff:
            return False, 'recent content', None
        file_names = set(files)
        for name in files + dirs:
            entry = base / name
            if entry.is_symlink():
                continue
            info = entry.stat(follow_symlinks=False)
            if info.st_dev != device:
                return False, 'mounted content', None
            if info.st_mtime >= cutoff:
                return False, 'recent content', None
            if name not in file_names or not statmod.S_ISREG(info.st_mode):
                continue
            # Zero is a sentinel on filesystems without stable inode numbers;
            # include the path so it cannot collapse unrelated files together.
            key = (info.st_dev, info.st_ino)
            if info.st_ino == 0:
                key = (info.st_dev, info.st_ino, str(entry))
            if key in entries:
                continue
            blocks = getattr(info, 'st_blocks', None)
            allocated = 0 if blocks is None else max(0, blocks) * 512
            entries[key] = (max(0, info.st_size), allocated)
    return True, 'expired generated output', entries


def reap_candidate(path, cutoff, active, apply, *, release=False):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    metadata = None
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if path.parent.name == 'disposable' and (path / '.retention.lock').exists():
                metadata = os.open('.retention.lock', os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd)
                info = os.fstat(metadata)
                if not statmod.S_ISREG(info.st_mode) or info.st_size or info.st_dev != os.fstat(fd).st_dev:
                    return None
                fcntl.flock(metadata, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print(f'keep (managed build active): {path}')
            return None
        ok, reason, entries = eligible(path, cutoff, active, metadata is not None, release)
        if not ok:
            if reason != 'recent content':
                print(f'keep ({reason}): {path}')
            return None
        if apply:
            if release:
                # A service or rollback may have started during a long dependency scan.
                base = path.parent.parent
                lock = base / 'lock'
                try:
                    lock.mkdir()
                except FileExistsError:
                    return None
                try:
                    if path not in release_candidates(base, process_paths()):
                        return None
                    shutil.rmtree(path)
                finally:
                    lock.rmdir()
            else:
                shutil.rmtree(path)
        return entries
    finally:
        if metadata is not None:
            os.close(metadata)
        os.close(fd)


def nested_roots(root):
    # Only direct workspace children, never arbitrary fixture interiors.
    for workspace in root.iterdir():
        if workspace.name in PRUNE | LEGACY_SANDBOXES.keys() | {'local-deploy', 'disposable'}:
            continue
        for part in (workspace, workspace / '.jait', workspace / '.jait/artifacts'):
            if (part.is_symlink() or not part.is_dir() or part.stat().st_dev != root.stat().st_dev
                    or (part / '.keep').exists()):
                break
        else:
            if (part / 'disposable').is_dir() and not (part / 'disposable').is_symlink():
                yield part


BUILD_ID = re.compile(r'[0-9a-f]{16}-[0-9]{13}')


def configured_releases():
    # Include the on-disk configuration even before systemd reloads it.
    output = []
    for args in (['show', '-p', 'ExecStart', '-p', 'WorkingDirectory'], ['cat']):
        output.append(subprocess.check_output(
            ['systemctl', '--user', '--no-pager', *args, 'jait-gateway.service'],
            text=True, timeout=5))
    return set(BUILD_ID.findall('\n'.join(output)))


def release_candidates(base, active):
    releases = base / 'releases'
    protected = configured_releases()
    known = {}
    for run in (base / 'runs').iterdir():
        if run.is_symlink() or not run.is_dir():
            continue
        plan_file = run / 'plan.json'
        if not plan_file.exists():
            continue
        if plan_file.is_symlink():
            raise ValueError('linked deployment plan')
        plan = json.loads(plan_file.read_text())
        key = plan['buildId']
        if not BUILD_ID.fullmatch(key) or plan['runtime'] != str(releases / key):
            continue
        runtime = releases / key
        if runtime.is_symlink() or not runtime.is_dir():
            continue
        activation = run / 'activation.json'
        backup = run / 'rollback.json'
        previous = set(BUILD_ID.findall(json.dumps(plan['previousArgv'])))
        if backup.is_symlink() or activation.is_symlink():
            raise ValueError('linked deployment evidence')
        if backup.exists():
            previous.update(BUILD_ID.findall(json.loads(backup.read_text())['override'] or ''))
        result = json.loads(activation.read_text()) if activation.exists() else {}
        if (result.get('passed') is not True or result.get('buildId') != key
                or not backup.exists() or (run / '.keep').exists()):
            protected.update({key, *previous})
            continue
        known[key] = previous
        if runtime in active or run in active or (runtime / '.keep').exists():
            protected.add(key)
    protected.update(sorted(known, key=lambda k: k[-13:], reverse=True)[:5])
    for key in list(protected):
        protected.update(known.get(key, ()))
    return [releases / key for key in known.keys() - protected]


def clean_releases(root, days, apply):
    base = root / 'local-deploy'
    for path in (base, base / 'runs', base / 'releases'):
        if (path.is_symlink() or not path.is_dir() or path.stat().st_dev != root.stat().st_dev
                or (path / '.keep').exists()):
            return
    lock = base / 'lock'
    if lock.exists() or lock.is_symlink():
        print('skip releases: deployment busy')
        return
    try:
        candidates_now = release_candidates(base, process_paths())
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f'skip releases: cannot verify deployment state ({type(error).__name__})')
        return
    cutoff = time.time() - max(days, 7) * 86400
    for path in candidates_now:
        if path.stat().st_dev != root.stat().st_dev or path.stat().st_mtime >= cutoff:
            continue
        entries = reap_candidate(path, cutoff, set(), apply, release=True)
        if entries is not None:
            size = format_bytes(measurement_total(entries)[1])
            action = 'removed' if apply else 'would remove'
            print(f'{action} retired release: {path} ({size} allocated)', flush=True)


def clean_project(root, days, apply):
    root = root.resolve(strict=True)
    if (root / '.keep').exists():
        return
    cleanup(root, days, apply)
    for nested in nested_roots(root):
        cleanup(nested, days, apply, scratch_only=True)
    clean_releases(root, days, apply)


def cleanup(root, days, apply=False, scratch_only=False):
    root = root.resolve(strict=True)
    lock_path = root / '.retention.lock'
    if lock_path.is_symlink():
        raise RuntimeError('retention lock must not be a symlink')
    with lock_path.open('a') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print('skip: legacy managed build or cleanup active')
            return []
        # Complete discovery before deleting anything. Never follow symlink ancestors.
        if scratch_only:
            disposable = root / 'disposable'
            if disposable.is_symlink() or disposable.stat().st_dev != root.stat().st_dev:
                return []
            found = [p for p in disposable.iterdir() if not p.is_symlink() and p.is_dir()]
        else:
            found = list(candidates(root))
        active = process_paths()
        cutoff = time.time() - days * 86400
        removed = []
        total_logical = 0
        total_allocated = 0
        last_activity_check = time.monotonic()
        for path in found:
            if path.stat().st_dev != root.stat().st_dev:
                print(f'keep (mount): {path}')
                continue
            if path.parent.parent in (root / 'contracts', root / 'source-review'):
                if (path.stat().st_mtime >= cutoff or path.parent in active
                        or not driver_layout(path)):
                    continue
            # Refresh activity for processes outside the managed runner.
            if apply and time.monotonic() - last_activity_check >= 1:
                active = process_paths()
                last_activity_check = time.monotonic()
            if any((parent / '.keep').exists() for parent in [path, *path.parents]
                   if parent == root or root in parent.parents):
                print(f'keep (.keep): {path}')
                continue
            if path.parent in active and path.parent.parent in (root / 'contracts', root / 'source-review'):
                continue
            entries = reap_candidate(path, cutoff, active, apply)
            if entries is None:
                continue
            logical, allocated = measurement_total(entries)
            total_logical += logical
            total_allocated += allocated
            print(f'{"remove" if apply else "would remove"}: {path} '
                  f'({format_bytes(allocated)} allocated, {format_bytes(logical)} logical)')
            removed.append(path)
        print(f'{len(removed)} expired generated directories; {"applied" if apply else "dry run"}; '
              f'{format_bytes(total_allocated)} allocated, {format_bytes(total_logical)} logical')
        if removed:
            print('allocated totals sum per-tree per-file st_blocks*512; hardlinks outside '
                  'each candidate or shared between candidates, reflinks and compression '
                  'can reduce actual reclaim')
        return removed


def run(root, name, command):
    if not re.fullmatch(r'[a-zA-Z0-9][a-zA-Z0-9_-]*', name):
        raise ValueError('run name must contain only letters, digits, _ or -')
    root.mkdir(parents=True, exist_ok=True)
    root = root.resolve()
    if (root / '.retention.lock').is_symlink() or (root / 'disposable').is_symlink():
        raise RuntimeError('managed output must not be a symlink')
    with (root / '.retention.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_SH)
        area = root / 'disposable' / f'{name}-{uuid.uuid4()}'
        for directory in ('tmp', 'cargo-target'):
            (area / directory).mkdir(parents=True)
        # Publish the directory and its lock together under the root lock.
        fd = os.open(area, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            fcntl.flock(fd, fcntl.LOCK_SH)
        except BaseException:
            os.close(fd)
            raise
    try:
        env = dict(os.environ, JAIT_DISPOSABLE_DIR=str(area), TMPDIR=str(area / 'tmp'),
                   TEMP=str(area / 'tmp'), TMP=str(area / 'tmp'),
                   CARGO_TARGET_DIR=str(area / 'cargo-target'))
        # A fresh target directory must still wait for any other jait_gateway compile.
        queue = ROOT / 'packages/gateway-rust/tooling/rustc-queue.sh'
        if (sys.platform == 'linux' and not env.get('RUSTC_WRAPPER')
                and not env.get('CARGO_BUILD_RUSTC_WRAPPER') and os.access(queue, os.X_OK)):
            env['RUSTC_WRAPPER'] = str(queue)
        print(f'Disposable output: {area}', flush=True)
        # Inherit the directory lock so children can outlive the wrapper safely.
        try:
            return subprocess.call(command, env=env, pass_fds=(fd,))
        finally:
            os.utime(area, None)  # retention begins when the command finishes
    finally:
        os.close(fd)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=ROOT / '.jait/artifacts')
    parser.add_argument('--days', type=int, default=7)
    parser.add_argument('--apply', action='store_true')
    parser.add_argument('--dry-run', action='store_true')
    parser.add_argument('--run', metavar='NAME')
    parser.add_argument('command', nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if args.days < 1:
        parser.error('--days must be at least 1')
    if args.run:
        command = args.command[1:] if args.command[:1] == ['--'] else args.command
        if not command:
            parser.error('--run requires -- command ...')
        return run(args.root, args.run, command)
    clean_project(args.root, args.days, args.apply and not args.dry_run)
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, RuntimeError, ValueError) as error:
        print(f'retention stopped safely: {error}', file=sys.stderr)
        sys.exit(1)
