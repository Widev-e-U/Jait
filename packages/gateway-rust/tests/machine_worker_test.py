"""Offline system tests of the exact scripts embedded by the gateway."""
import base64
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess as sp
import sys
import tempfile
import unittest
import uuid

WORKER = Path(__file__).resolve().parents[1] / "src/runtime/machines/worker"
COMMON = (WORKER / "common.py").read_text()


def launch(operation, root, **args):
    message = base64.b64encode(json.dumps(dict(directory=str(root), **args)).encode()).decode()
    support = (WORKER / ("windows.py" if os.name == "nt" else "posix.py")).read_text() if operation == "job" else ""
    program = "\n".join((COMMON, support, (WORKER / (operation + ".py")).read_text()))
    return sp.Popen([sys.executable, "-I", "-c", program, message], stdin=sp.DEVNULL,
                    stdout=sp.PIPE, stderr=sp.PIPE, text=True, env=dict(os.environ, JAIT_EXAMPLE_SECRET="not-for-task"))


def result(process):
    out, err = process.communicate(timeout=18)
    if process.returncode or err:
        raise AssertionError((process.returncode, err, out[:256]))
    return json.loads(out.strip().removeprefix("JAIT_MACHINE_V1 "))


def budget(isolated=False, timeout=10):
    return dict(cpu=1, memoryMib=1024, diskMib=256, reserveDiskMib=1, timeoutSeconds=timeout,
                isolated=isolated, strictLimits=False)


@unittest.skipIf(os.name != "posix" or os.geteuid() == 0, "Dedicated non-root POSIX account required")
class MachineWorker(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.id = str(uuid.uuid4())
        self.base = self.root / ".jait/artifacts/disposable"
        self.path = self.base / ("machine-" + self.id)

    def test_health_uses_effective_parent_and_worker_resource_limits(self):
        scope = {}
        probe = (WORKER / "doctor.py").read_text().rsplit("main(doctor)", 1)[0]
        exec(COMMON + "\n" + probe, scope)
        estimate = scope["cgroup_limits"]
        leaf = self.root / "user.slice" / "node.scope"
        leaf.mkdir(parents=True)
        for group, cap, usage, quota in [(self.root, 12000, 3000, "max"),
                                         (leaf.parent, 8000, 7700, 250000),
                                         (leaf, 6000, 4000, 400000)]:
            (group / "cpu.max").write_text(f"{quota} 100000")
            (group / "memory.current").write_text(str(usage * 1024 ** 2))
            (group / "memory.max").write_text(str(cap * 1024 ** 2))
        membership = "0::/user.slice/node.scope"
        self.assertEqual(estimate(16, 20000, self.root, membership), (2, 300))
        (leaf / "memory.high").write_text(str(3900 * 1024 ** 2))
        self.assertEqual(estimate(16, 20000, self.root, membership), (2, 0))
        self.assertEqual(estimate(1, 200, self.root, "0::/../other"), (1, 200))

    def test_mount_check_includes_bind_mounts_and_escaped_paths(self):
        scope = {}
        exec(COMMON, scope)
        root = Path("/repo/My job")
        mounted = scope["nested_mount"]
        for point in (rb"/repo/My\040job", rb"/repo/My\040job/checkout/storage"):
            self.assertTrue(mounted(root, [b"45 29 8:1 / " + point + b" rw - ext4 /dev/example rw"]))
        self.assertFalse(mounted(root, [rb"45 29 8:1 / /repo/My\040jobs rw - ext4 /dev/example rw"]))
        self.assertTrue(mounted(root, [b"invalid"]))

    def test_artifacts_are_separate_and_output_is_bounded(self):
        command = ('test -z "$JAIT_EXAMPLE_SECRET" && test -d "$JAIT_BROWSER_PROFILE" '
                   '&& test -d "$JAIT_DOWNLOADS" && echo done > "$JAIT_ARTIFACTS/result" '
                   '&& python3 -c \'print("z"*30000)\'')
        report = result(launch("job", self.root, job=self.id, command=command, budget=budget()))
        self.assertEqual(report.get("state"), "succeeded", str(report)[:256])
        self.assertEqual((self.root / report["artifacts"] / "result").read_text(), "done\n")
        self.assertTrue(report["truncated"])
        self.assertTrue(report["cleaned"])
        self.assertLessEqual(len(report["output"]), 24576)
        self.assertFalse(self.path.exists())

    @unittest.skipUnless(sys.platform == "linux" and shutil.which("setsid"), "Requires Linux sessions")
    def test_detached_helpers_end_with_the_job(self):
        command = 'setsid sh -c \'echo $$ > "$JAIT_ARTIFACTS/helper"; exec sleep 15\' & sleep 0.3'
        report = result(launch("job", self.root, job=self.id, command=command, budget=budget()))
        self.assertEqual(report.get("state"), "succeeded", report)
        pid = int((self.root / report["artifacts"] / "helper").read_text())
        self.assertFalse(Path("/proc", str(pid)).exists(), "left a helper running")

    def test_disk_reserve_refuses_before_creating_a_workspace(self):
        limited = budget()
        limited["reserveDiskMib"] = shutil.disk_usage(self.root).total // (1024 * 1024)
        report = result(launch("job", self.root, job=self.id, command="touch wrong", budget=limited))
        self.assertEqual(report, {"error": "disk"})
        self.assertFalse((self.root / "wrong").exists())
        self.assertFalse(self.base.exists())

    def test_preparation_can_stop_the_next_step_before_spawn(self):
        import time
        from unittest.mock import patch
        scope = {}
        worker = (WORKER / "job.py").read_text().rsplit("main(run_job)", 1)[0]
        exec("\n".join((COMMON, (WORKER / "posix.py").read_text(), worker)), scope)
        self.path.mkdir(parents=True)
        (self.path / ".machine-job").write_text(self.id)
        def run(floor):
            return scope["execute"](["/bin/true"], self.root, {}, time.monotonic() + 10,
                                    {"floor": floor}, self.path)
        with patch.object(sp, "Popen", side_effect=AssertionError("started after disk limit")):
            self.assertEqual(run(shutil.disk_usage(self.path).total + 1), ("diskLimit", None, "", False))
        stop = result(launch("control", self.root, job=self.id, signal="stop"))
        self.assertTrue(stop["signalled"])
        with patch.object(sp, "Popen", side_effect=AssertionError("started after cancellation")):
            self.assertEqual(run(0), ("cancelled", None, "", False))

    def test_failure_and_timeout(self):
        for command, state in [("exit 12", "failed"), ("sleep 30", "timedOut")]:
            report = result(launch("job", self.root, job=self.id, command=command, budget=budget(timeout=1)))
            self.assertEqual(report["state"], state)
            self.assertFalse(self.path.exists())

    def test_desktop_requires_renewal_and_ignores_signals_for_other_jobs(self):
        job = launch("job", self.root, job=self.id, command="sleep 15", budget=budget(), leaseSeconds=2)
        try:
            self.assertEqual(job.stdout.readline(), "\n")
            self.assertEqual(result(launch("control", self.root, job=str(uuid.uuid4()), signal="stop")), {"error": "worker"})
            self.assertEqual(result(launch("control", self.root, job=self.id, signal="anything")), {"error": "worker"})
            self.assertTrue(result(launch("control", self.root, job=self.id, signal="renew"))["signalled"])
            report = result(job)
            self.assertEqual(report["state"], "interrupted")
            self.assertTrue(report["cleaned"])
        finally:
            if job.poll() is None:
                job.terminate()
                job.communicate(timeout=10)

    @unittest.skipUnless(sys.platform == "linux", "Concurrent Linux worker test")
    def test_stopping_one_job_while_cleaning_keeps_its_neighbor_and_results(self):
        # Hold both commands on pipes while a concurrent doctor tries to
        # reclaim their work areas. Release only the job which should finish.
        other = str(uuid.uuid4())
        os.mkfifo(self.root / "hold")
        os.mkfifo(self.root / "release")
        gate = os.open(self.root / "release", os.O_RDWR | os.O_NONBLOCK)
        self.addCleanup(os.close, gate)
        left = launch("job", self.root, job=self.id, command="cat hold", budget=budget())
        right = launch("job", self.root, job=other, budget=budget(),
                       command='read -r value < release && echo "$value" > "$JAIT_ARTIFACTS/result"')
        try:
            self.assertEqual(left.stdout.readline(), "\n")
            self.assertEqual(right.stdout.readline(), "\n")
            health = result(launch("doctor", self.root, tools=[], expired=[self.id, other]))
            self.assertEqual(health["reclaimed"], 0)
            self.assertTrue(result(launch("control", self.root, job=self.id, signal="stop"))["signalled"])
            stopped = result(left)
            self.assertEqual(stopped["state"], "cancelled")
            self.assertTrue(stopped["cleaned"])
            self.assertFalse(self.path.exists())
            self.assertTrue((self.base / ("machine-" + other)).is_dir())
            os.write(gate, b"preserved\n")
            completed = result(right)
            self.assertEqual(completed["state"], "succeeded")
            self.assertTrue(completed["cleaned"])
            self.assertEqual((self.root / completed["artifacts"] / "result").read_text(), "preserved\n")
            self.assertFalse((self.base / ("machine-" + other)).exists())
        finally:
            for process in (left, right):
                if process.returncode is None:
                    process.terminate()
                    process.communicate(timeout=10)

    def test_control_does_not_follow_an_existing_marker(self):
        self.path.mkdir(parents=True)
        (self.path / ".machine-job").write_text(self.id)
        protected = self.root / "protected"
        protected.write_text("unchanged")
        (self.path / ".cancel").symlink_to(protected)
        self.assertEqual(result(launch("control", self.root, job=self.id, signal="stop")), {"error": "worker"})
        self.assertEqual(protected.read_text(), "unchanged")

    def test_only_expired_marked_jobs_are_cleaned(self):
        self.path.mkdir(parents=True)
        other = self.base / "other"
        other.mkdir()
        (other / "keep").touch()
        bad = str(uuid.uuid4())
        bad_path = self.base / ("machine-" + bad)
        bad_path.symlink_to(other)
        args = dict(tools=["git"], expired=[bad, self.id, "../other"])
        self.assertEqual(result(launch("doctor", self.root, **args))["reclaimed"], 0)
        (self.path / ".machine-job").write_text(self.id)
        (self.path / ".keep").touch()
        self.assertEqual(result(launch("doctor", self.root, **args))["reclaimed"], 0)
        (self.path / ".keep").unlink()
        health = result(launch("doctor", self.root, **args))
        self.assertEqual(health["reclaimed"], 1)
        self.assertIn("git", health["tools"])
        self.assertGreater(health["memoryMib"], 0)
        self.assertTrue((other / "keep").exists())
        self.assertFalse(self.path.exists())

    def test_cleanup_refuses_live_or_redirected_workspaces(self):
        import fcntl
        self.path.mkdir(parents=True)
        (self.path / ".machine-job").write_text(self.id)
        protected = self.root / "protected"
        protected.mkdir()
        (protected / "data").write_text("private")
        (self.path / "link").symlink_to(protected)
        args = dict(tools=[], expired=[self.id])
        fd = os.open(self.path, os.O_RDONLY | os.O_DIRECTORY)
        try:
            fcntl.flock(fd, fcntl.LOCK_SH)
            self.assertEqual(result(launch("doctor", self.root, **args))["reclaimed"], 0)
            self.assertTrue(self.path.exists())
        finally:
            os.close(fd)
        self.assertEqual(result(launch("doctor", self.root, **args))["reclaimed"], 1)
        self.assertEqual((protected / "data").read_text(), "private")
        self.assertFalse(self.path.exists())

    def test_rejects_redirected_scratch_root(self):
        (self.root / ".jait").symlink_to(self.root)
        report = result(launch("job", self.root, job=self.id, command="touch wrong", budget=budget()))
        self.assertEqual(report, {"error": "worker"})
        self.assertFalse((self.root / "wrong").exists())

    def test_disposable_checkout_and_revision(self):
        def git(*args):
            return sp.check_output(["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                                    "-c", "commit.gpgSign=false", "-c", "core.hooksPath=/dev/null", *args],
                                   cwd=self.root, text=True).strip()
        git("init", "-q")
        (self.root / "file").write_text("committed")
        git("add", "file")
        git("commit", "-qm", "test")
        head = git("rev-parse", "HEAD")
        (self.root / "file").write_text("local edits")
        args = dict(job=self.id, command="cat file && echo changed >file", budget=budget(True))
        self.assertEqual(result(launch("job", self.root, revision="a" * 40, **args)), {"error": "revision"})
        report = result(launch("job", self.root, revision=head, **args))
        self.assertEqual(report.get("output"), "committed", report)
        self.assertEqual((self.root / "file").read_text(), "local edits")
        self.assertFalse(self.path.exists())

    @unittest.skipUnless(sys.platform == "linux" and shutil.which("xvfb-run") and shutil.which("xauth"),
                         "Virtual display dependencies unavailable")
    def test_observation_is_scoped_to_virtual_framebuffer(self):
        # The worker emits one heartbeat per second, including immediately
        # after spawn. By its second heartbeat the virtual screen is ready.
        job = launch("job", self.root, job=self.id, desktop=True, command="sleep 10", budget=budget(timeout=14))
        try:
            self.assertEqual(job.stdout.readline(), "\n")
            self.assertEqual(job.stdout.readline(), "\n")
            screen = result(launch("frame", self.root, job=self.id))
            self.assertTrue(base64.b64decode(screen["png"]).startswith(b"\x89PNG\r\n\x1a\n"))
            self.assertEqual(result(launch("frame", self.root, job=str(uuid.uuid4()))), {"error": "worker"})
            self.assertEqual(result(launch("doctor", self.root, tools=[], expired=[self.id]))["reclaimed"], 0)
            signal_result = result(launch("control", self.root, job=self.id, signal="stop"))
            self.assertTrue(signal_result["signalled"])
            self.assertEqual(result(job)["state"], "cancelled")
            self.assertFalse(self.path.exists())
        finally:
            if job.poll() is None:
                job.send_signal(signal.SIGTERM)
                job.communicate(timeout=12)


if __name__ == "__main__":
    unittest.main()
