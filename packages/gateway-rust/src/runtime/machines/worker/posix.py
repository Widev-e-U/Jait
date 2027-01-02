def adopt_orphans():
    # Keep double-forked Linux helpers attached to this one worker. This
    # interpreter supervises a single job, with no unrelated child processes.
    if PLATFORM == "linux":
        try:
            import ctypes
            return ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) == 0  # PR_SET_CHILD_SUBREAPER
        except (AttributeError, OSError):
            pass
    return False


def reap_orphans():
    # Reap only our own direct children after waiting for the task leader.
    # An unreaped child holds its PID until waitpid, preventing PID reuse.
    until = time.monotonic() + 1
    while time.monotonic() < until:
        try:
            children = Path("/proc/thread-self/children").read_text().split()
        except OSError:
            return
        remaining = False
        for pid in map(int, children):
            try:
                if os.waitpid(pid, os.WNOHANG)[0] == 0:
                    os.kill(pid, signal.SIGKILL)
                remaining = True
            except (ChildProcessError, ProcessLookupError, PermissionError):
                continue
        if not remaining:
            return
        time.sleep(0.01)


def stop_group(pid):
    try:
        # Let cooperating children (notably Xvfb) remove their locks.
        os.killpg(pid, signal.SIGTERM)
        time.sleep(0.25)
        os.killpg(pid, signal.SIGKILL)
    except (OSError, sp.SubprocessError):
        pass


def guard(pid, deadline):
    # The node transport kills the outer process group on disconnect. Keep a
    # small independent reaper for the task's group if Python receives SIGKILL.
    read_end, write_end = os.pipe()
    watcher = os.fork()
    if not watcher:
        import select
        try:
            os.setsid()
            os.close(write_end)
            for fd in (0, 1, 2):
                try:
                    os.close(fd)
                except OSError:
                    pass
            ready, _, _ = select.select([read_end], [], [], max(0, deadline - time.monotonic()) + 2)
            if not ready or os.read(read_end, 1) != b"d":
                stop_group(pid)
        finally:
            os._exit(0)
    os.close(read_end)
    return watcher, write_end


def release(watcher):
    if watcher:
        pid, fd = watcher
        try:
            os.write(fd, b"d")
        except OSError:
            pass
        close(fd)
        os.waitpid(pid, 0)


def running(process):
    # Hold the leader's PID until all signals to the group have been sent.
    # Otherwise poll() can free it for another process before killpg().
    if process.returncode is not None:
        return False
    if hasattr(os, "waitid") and hasattr(os, "WNOWAIT"):
        flags = os.WNOHANG | os.WNOWAIT | os.WEXITED
        return os.waitid(os.P_PID, process.pid, flags) is None
    return process.poll() is None
