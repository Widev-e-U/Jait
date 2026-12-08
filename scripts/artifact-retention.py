#!/usr/bin/env python3
"""Linux host retention for explicitly disposable output; report only by default."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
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


def walk(path):
    """Never traverse links/mounts; abort rather than delete after a partial scan."""
    device = path.stat().st_dev
    count = 0
    for directory, dirs, files in os.walk(path, followlinks=False, onerror=raise_error):
        base = Path(directory)
        if any(not (base / d).is_symlink() and (base / d).stat().st_dev != device for d in dirs):
            raise RuntimeError(f'mounted content: {base}')
        dirs[:] = [d for d in dirs if not (base / d).is_symlink()]
        count += len(dirs) + len(files) + 1
        if count > MAX_ENTRIES:
            raise RuntimeError(f'scan limit exceeded: {path}')
        yield base, dirs, files


def raise_error(error):
    raise error


def candidates(root):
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


def is_system_service(proc):
    # sd-pam intentionally disables ptrace; it cannot be a build worker. Require
    # both the systemd user init scope and the real systemd parent executable.
    try:
        status = (proc / 'status').read_text().splitlines()
        parent = next(line.split()[1] for line in status if line.startswith('PPid:'))
        comm = (proc / 'comm').read_text().strip()
        if comm == 'gpg-agent':
            return ((proc / 'cgroup').read_text().strip()
                    == f'0::/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service/app.slice/gpg-agent.service'
                    and Path(os.readlink(Path('/proc') / parent / 'exe')).resolve()
                    == Path('/usr/lib/systemd/systemd').resolve())
        return (comm == '(sd-pam)'
                and (proc / 'cgroup').read_text().strip()
                == f'0::/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service/init.scope'
                and Path(os.readlink(Path('/proc') / parent / 'exe')).resolve()
                == Path('/usr/lib/systemd/systemd').resolve())
    except (OSError, StopIteration):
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


def eligible(path, cutoff, active):
    if path in active:
        return False, 'active process'
    for base, dirs, files in walk(path):
        if '.git' in dirs or '.git' in files or '.keep' in files:
            return False, 'source checkout or .keep'
        if base.stat().st_mtime >= cutoff:
            return False, 'recent content'
        for name in files + dirs:
            entry = base / name
            if entry.is_symlink():
                continue
            if entry.stat().st_dev != path.stat().st_dev:
                return False, 'mounted content'
            if entry.stat().st_mtime >= cutoff:
                return False, 'recent content'
    return True, 'expired generated output'


def reap_candidate(path, cutoff, active, apply):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print(f'keep (managed build active): {path}')
            return False
        ok, reason = eligible(path, cutoff, active)
        if not ok:
            if reason != 'recent content':
                print(f'keep ({reason}): {path}')
            return False
        print(f'{"remove" if apply else "would remove"}: {path}')
        if apply:
            shutil.rmtree(path)
        return True
    finally:
        os.close(fd)


def cleanup(root, days, apply=False):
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
        found = list(candidates(root))
        active = process_paths()
        cutoff = time.time() - days * 86400
        removed = []
        last_activity_check = time.monotonic()
        for path in found:
            if path.stat().st_dev != root.stat().st_dev:
                print(f'keep (mount): {path}')
                continue
            # Refresh activity for processes outside the managed runner.
            if apply and time.monotonic() - last_activity_check >= 1:
                active = process_paths()
                last_activity_check = time.monotonic()
            if any((parent / '.keep').exists() for parent in [path, *path.parents]
                   if parent == root or root in parent.parents):
                print(f'keep (.keep): {path}')
                continue
            if reap_candidate(path, cutoff, active, apply):
                removed.append(path)
        print(f'{len(removed)} expired generated directories; {"applied" if apply else "dry run"}')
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
    cleanup(args.root, args.days, args.apply and not args.dry_run)
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, RuntimeError, ValueError) as error:
        print(f'retention stopped safely: {error}', file=sys.stderr)
        sys.exit(1)
