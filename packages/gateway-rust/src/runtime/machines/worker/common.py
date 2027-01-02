"""Jait machine worker. The gateway embeds this module, followed by one operation.

No credentials enter this interpreter. Requests and results use one bounded JSON
envelope. A task inherits a small build environment, never the gateway environment.
"""
import base64
import json
import os
from pathlib import Path
import re
import shutil
import signal
import stat
import subprocess as sp
import sys
import time

MIB = 1024 * 1024
WINDOWS = os.name == "nt"
PLATFORM = "windows" if WINDOWS else ("macos" if sys.platform == "darwin" else "linux")
JOB_ID = re.compile(r"[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}")


def directory(parent, name, create=False):
    path = parent / name
    if create:
        path.mkdir(mode=0o700, exist_ok=True)
    if path.is_symlink() or not path.is_dir() or path.resolve() != path:
        raise ValueError("directory")
    return path


def area(root, name, create=False):
    base = root
    for part in (".jait", "artifacts", name):
        base = directory(base, part, create)
    return base


def job_path(root, job):
    if not JOB_ID.fullmatch(job):
        raise ValueError("job")
    return directory(area(root, "disposable"), "machine-" + job)


def locked(path, shared):
    if WINDOWS:
        return None
    import fcntl
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_NB | (fcntl.LOCK_SH if shared else fcntl.LOCK_EX))
        return fd
    except BaseException:
        os.close(fd)
        raise


def close(fd):
    if fd is not None:
        os.close(fd)


def read_regular(path, limit):
    if path.is_symlink() or not stat.S_ISREG(path.lstat().st_mode):
        raise ValueError("not a file")
    fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))
    with os.fdopen(fd, "rb") as f:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > limit:
            raise ValueError("invalid file")
        return f.read(limit)


def marked(path, job):
    return not os.path.lexists(path / ".keep") and read_regular(path / ".machine-job", 64) == job.encode()


def nested_mount(path, lines):
    # Linux mountinfo escapes whitespace and backslashes as octal sequences.
    prefix = os.fsencode(path)
    for line in lines:
        fields = line.split()
        if len(fields) < 6:
            return True
        point = re.sub(rb"\\([0-7]{3})", lambda m: bytes([int(m[1], 8)]), fields[4])
        if point == prefix or point.startswith(prefix + b"/"):
            return True
    return False


def remove_scratch(path, job, lock):
    if not marked(path, job) or (lock is not None and not os.path.samestat(path.lstat(), os.fstat(lock))):
        return False
    if PLATFORM == "linux":
        # rmtree does not follow directory symlinks, but it does cross bind mounts.
        with open("/proc/self/mountinfo", "rb") as f:
            data = f.read(4 * MIB)
        if not data or len(data) >= 4 * MIB or nested_mount(path, data.splitlines()):
            return False
    else:
        def error(exc):
            raise exc
        for parent, dirs, _ in os.walk(path, onerror=error):
            if os.path.ismount(parent):
                return False
            if WINDOWS and any(getattr((Path(parent) / d).lstat(), "st_file_attributes", 0) & 1024 for d in dirs):
                return False
    if not marked(path, job) or (lock is not None and not os.path.samestat(path.lstat(), os.fstat(lock))):
        return False
    shutil.rmtree(path)
    return True


def revision(root):
    try:
        head = sp.check_output(["git", "-C", str(root), "rev-parse", "--verify", "HEAD"],
                               stderr=sp.DEVNULL, stdin=sp.DEVNULL, timeout=4).decode().strip()
        if re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", head):
            return head
    except (OSError, sp.SubprocessError, UnicodeError):
        pass
    return None


def main(operation):
    try:
        request = json.loads(base64.b64decode(sys.argv[1], validate=True))
        root = Path(request["directory"])
        if not root.is_absolute() or root.parent == root or root.resolve(strict=True) != root:
            raise ValueError("checkout")
        if root == Path.home() or not root.is_dir():
            raise ValueError("checkout")
        if not WINDOWS and os.geteuid() == 0:
            raise PermissionError("root")
        os.chdir(root)
        os.umask(0o077)
        result = operation(root, request)
    except (Exception, KeyboardInterrupt):
        result = {"error": "worker"}
    print("JAIT_MACHINE_V1 " + json.dumps(result, ensure_ascii=True, separators=(",", ":")), flush=True)
