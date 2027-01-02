def memory():
    if WINDOWS:
        import ctypes
        data = (ctypes.c_ulonglong * 8)()
        data[0] = ctypes.sizeof(data)
        if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(data)):
            raise OSError("memory")
        return data[2] // MIB
    if PLATFORM == "macos":
        report = sp.check_output(["/usr/bin/vm_stat"], timeout=3).decode()
        size = int(re.search(r"page size of (\d+)", report)[1])
        return sum(int(v) for v in re.findall(r"Pages (?:free|inactive):\s+(\d+)", report)) * size // MIB
    lines = Path("/proc/meminfo").read_text().splitlines()
    return int(next(line.split()[1] for line in lines if line.startswith("MemAvailable:"))) // 1024


def cgroup_limits(cpu, available, base, membership):
    """Use the tightest visible v2 parent. A service can share its parent's quota."""
    relative = next((s[3:] for s in membership.splitlines() if s.startswith("0::")), "/")
    parts = Path(relative.lstrip("/")).parts
    if ".." in parts:
        parts = ()
    group = base
    for part in ("", *parts[:64]):
        group = group / part
        try:
            quota, period = (group / "cpu.max").read_text().split()
            cpu = min(cpu, max(1, int(quota) // int(period)))
        except (OSError, ValueError, ZeroDivisionError):
            pass
        try:
            used = int((group / "memory.current").read_text())
        except (OSError, ValueError):
            continue
        for limit in ("memory.high", "memory.max"):
            try:
                cap = int((group / limit).read_text())
                available = min(available, max(0, cap - used) // MIB)
            except (OSError, ValueError):
                pass
    return cpu, available


def reclaim(root, expired):
    # Only IDs that the owning gateway recorded as expired for this machine.
    count = 0
    for job in expired[:32]:
        try:
            path = job_path(root, job)
            fd = locked(path, False)
            try:
                if remove_scratch(path, job, fd):
                    count += 1
            finally:
                close(fd)
        except (ValueError, OSError):
            continue
    return count


def doctor(root, request):
    reclaimed = reclaim(root, request.get("expired", []))
    space = shutil.disk_usage(root)
    cpu = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else os.cpu_count()
    tools = [name for name in request["tools"] if shutil.which(name)]
    service = request.get("service")
    state = None
    if service:
        state = "unknown"
        if PLATFORM == "linux" and "systemctl" in tools:
            result = sp.run(["/usr/bin/systemctl", "is-active", "--", service], timeout=4,
                            stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.DEVNULL)
            status = result.stdout.strip().decode("ascii", "ignore")
            if status in ("active", "inactive", "failed", "activating", "deactivating"):
                state = status
    strict = False
    available = memory()
    controls = set()
    if PLATFORM == "linux":
        try:
            base = Path("/sys/fs/cgroup")
            cpu, available = cgroup_limits(cpu or 1, available, base, Path("/proc/self/cgroup").read_text())
            controls = set((base / "cgroup.controllers").read_text().split())
        except OSError:
            pass
    if "systemd-run" in tools and {"cpu", "memory"} <= controls:
        try:
            strict = sp.run(["/usr/bin/systemctl", "--user", "show-environment"], timeout=3,
                            stdin=sp.DEVNULL, stdout=sp.DEVNULL, stderr=sp.DEVNULL).returncode == 0
        except (OSError, sp.TimeoutExpired):
            pass
    return dict(platform=PLATFORM, cpu=cpu or 1, memoryMib=available, diskMib=space.free // MIB,
                loadMilli=int(os.getloadavg()[0] * 1000) if hasattr(os, "getloadavg") else 0,
                diskTotalMib=(space.total + MIB - 1) // MIB, freePercent=space.free * 100 // space.total,
                tools=tools, revision=revision(root),
                serviceState=state, strictLimits=strict, reclaimed=reclaimed)


main(doctor)
