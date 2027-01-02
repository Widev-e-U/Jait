import threading


def execute(argv, cwd, env, deadline, limits, scratch):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        return "timedOut", None, "", False
    # The preceding checkout step can finish after a stop request or consume
    # the remaining disk budget. Do not start the next process in either case.
    if os.path.lexists(scratch / ".cancel"):
        return "cancelled", None, "", False
    if shutil.disk_usage(scratch).free < limits["floor"]:
        return "diskLimit", None, "", False
    subreaper = adopt_orphans()
    process = sp.Popen(argv, cwd=cwd, env=env, stdin=sp.DEVNULL, stdout=sp.PIPE,
                       stderr=sp.STDOUT, start_new_session=not WINDOWS)
    watcher = None
    output = bytearray()
    truncated = False

    def drain():
        nonlocal truncated
        while True:
            chunk = process.stdout.read1(8192)
            if not chunk:
                break
            output.extend(chunk)
            if len(output) > 24576:
                truncated = True
                del output[:-24576]

    state = None
    try:
        watcher = guard(process.pid, deadline)
        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        check_at = time.monotonic()
        while running(process):
            now = time.monotonic()
            if now >= deadline:
                state = "timedOut"
                break
            if os.path.lexists(scratch / ".cancel"):
                state = "cancelled"
                break
            if now >= check_at:
                check_at = now + 1
                if limits.get("lease"):
                    pulse = scratch / ".pulse"
                    if pulse.exists():
                        pulse.unlink()
                        limits["renewed"] = now
                    elif now - limits["renewed"] >= limits["lease"]:
                        state = "interrupted"
                        break
                # A disconnected SSH client closes the stdout pipe.
                print("", flush=True)
                if shutil.disk_usage(scratch).free < limits["floor"]:
                    state = "diskLimit"
                    break
            time.sleep(min(0.1, deadline - now))
    finally:
        if process.returncode is None:
            stop_group(process.pid)
        release(watcher)
        process.wait(timeout=5)
        if subreaper:
            reap_orphans()
    reader.join(timeout=2)
    if state is None and shutil.disk_usage(scratch).free < limits["floor"]:
        state = "diskLimit"
    return (state or ("succeeded" if process.returncode == 0 else "failed"),
            process.returncode, bytes(output).decode("utf-8", "replace"), truncated)


def build_environment(root, scratch, results, policy):
    env = {k: os.environ[k] for k in (
        "PATH", "LANG", "LC_ALL", "TZ", "SystemRoot", "SYSTEMROOT", "WINDIR", "COMSPEC",
        "PATHEXT", "ProgramFiles", "ProgramFiles(x86)", "NUMBER_OF_PROCESSORS", "RUSTUP_HOME",
    ) if k in os.environ}
    for key, name in (("TMPDIR", "tmp"), ("HOME", "home"), ("JAIT_BROWSER_PROFILE", "browser"),
                      ("JAIT_DOWNLOADS", "downloads"), ("CARGO_TARGET_DIR", "cargo-target")):
        env[key] = str(directory(scratch, name, True))
    env.update(TEMP=env["TMPDIR"], TMP=env["TMPDIR"], USERPROFILE=env["HOME"],
               XDG_CACHE_HOME=str(scratch / "cache"), XDG_CONFIG_HOME=str(scratch / "config"),
               JAIT_ARTIFACTS=str(results), JAIT_DISPOSABLE_DIR=str(scratch),
               GIT_TERMINAL_PROMPT="0", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
               CARGO_BUILD_JOBS=str(policy["cpu"]), MAKEFLAGS="-j" + str(policy["cpu"]),
               JAIT_MEMORY_MIB=str(policy["memoryMib"]), JAIT_DISK_MIB=str(policy["diskMib"]))
    if (Path.home() / ".rustup").is_dir():
        env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
    return env


def run_job(root, req):
    job = req["job"]
    if not JOB_ID.fullmatch(job):
        raise ValueError("job")
    budget = req["budget"]
    deadline = time.monotonic() + budget["timeoutSeconds"]
    head = revision(root)
    if req.get("revision") and req["revision"] != head:
        return {"error": "revision"}
    if budget["isolated"] and not head:
        return {"error": "checkout"}
    if hasattr(os, "sched_setaffinity"):
        available = sorted(os.sched_getaffinity(0))
        start = int(job[-8:], 16) % len(available)
        os.sched_setaffinity(0, (available + available)[start:start + budget["cpu"]])
    space = shutil.disk_usage(root)
    reserve = max(budget["reserveDiskMib"] * MIB, (space.total * 15 + 99) // 100)
    limits = {"floor": max(reserve, space.free - budget["diskMib"] * MIB)}
    if req.get("leaseSeconds"):
        limits.update(lease=req["leaseSeconds"], renewed=time.monotonic())
    if space.free < reserve + budget["diskMib"] * MIB:
        return {"error": "disk"}
    scratch = area(root, "disposable", True) / ("machine-" + job)
    scratch.mkdir(mode=0o700)
    lock = locked(scratch, True)
    screen = None
    results = None
    outcome = {"error": "worker"}
    try:
        (scratch / ".machine-job").write_text(job)
        results = area(root, "machine-results", True) / job
        results.mkdir(mode=0o700)
        env = build_environment(root, scratch, results, budget)
        cwd = root
        if budget["isolated"]:
            cwd = scratch / "checkout"
            for args in (["clone", "-q", "--no-checkout", "--no-hardlinks", "--local", "--", str(root), str(cwd)],
                         ["-C", str(cwd), "checkout", "--detach", "-q", head]):
                state, _, _, _ = execute(["git", "-c", "protocol.allow=never", "-c", "protocol.file.allow=always",
                                           "-c", "core.hooksPath=" + os.devnull] + args, root, env, deadline, limits, scratch)
                if state != "succeeded":
                    if state == "failed":
                        return {"error": "checkout"}
                    outcome = dict(state=state, exitCode=None, output="", truncated=False, revision=head)
                    return outcome
        command = req["command"]
        argv = ([str(Path(os.environ["SystemRoot"]) / "System32" / "cmd.exe"), "/D", "/S", "/C", command]
                if WINDOWS else ["/bin/sh", "-c", command])
        if req.get("desktop"):
            screen = locked(directory(scratch, "screen", True), True)
            fb = "/proc/{}/fd/{}".format(os.getpid(), screen)
            argv = ["xvfb-run", "-a", "-s", "-screen 0 1280x720x24 -nolisten tcp -fbdir " + fb] + argv
        if budget["strictLimits"]:
            for key in ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"):
                if key in os.environ:
                    env[key] = os.environ[key]
            argv = ["/usr/bin/systemd-run", "--user", "--scope", "--quiet",
                    "--unit=jait-machine-" + job, "--property=CPUQuota={}%".format(budget["cpu"] * 100),
                    "--property=MemoryMax={}M".format(budget["memoryMib"])] + argv
        state, code, output, truncated = execute(argv, cwd, env, deadline, limits, scratch)
        outcome = dict(state=state, exitCode=code, output=output, truncated=truncated, revision=head)
        return outcome
    finally:
        close(screen)
        try:
            if results:
                try:
                    results.rmdir()
                except OSError:
                    outcome["artifacts"] = str(results.relative_to(root))
            outcome["cleaned"] = remove_scratch(scratch, job, lock)
        except (ValueError, OSError):
            outcome["cleaned"] = False
        finally:
            close(lock)


main(run_job)
