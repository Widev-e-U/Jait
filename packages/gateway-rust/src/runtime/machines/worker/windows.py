"""Process control for the Windows worker, embedded instead of the POSIX reaper."""


def adopt_orphans():
    return False


def guard(pid, deadline):
    return None


def release(watcher):
    pass


def running(process):
    return process.poll() is None


def stop_group(pid):
    try:
        sp.run([str(Path(os.environ["SystemRoot"]) / "System32" / "taskkill.exe"),
                "/F", "/T", "/PID", str(pid)], timeout=5,
               stdin=sp.DEVNULL, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    except (OSError, sp.SubprocessError):
        pass
