"""Small regression checks for the same worker paths used by real Docker runs."""
from contextlib import redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

import matrix_binaries as matrix


def success(name):
    return f"test {name} ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out;\n"


class MatrixTests(unittest.TestCase):
    def setUp(self):
        disposable = matrix.ART / "disposable"
        disposable.mkdir(parents=True, exist_ok=True)
        tmp = tempfile.TemporaryDirectory(prefix="matrix-runner-", dir=disposable)
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name)

    def invoke(self, *args):
        with patch.dict(os.environ, JAIT_DISPOSABLE_DIR=str(self.work)), patch.object(
            sys, "argv", ["matrix", *args]
        ):
            matrix.main()

    def test_refresh_reuses_target_and_holds_lock_through_verification(self):
        lane = self.work / "lane"
        root = lane / "frozen-source"
        validator = matrix.runpy.run_path(str(matrix.HERE / "validate-frozen.py"),
                                           init_globals={"SNAPSHOT_LABEL": "matrix-local"})
        self.assertEqual(validator["OUTPUT"], matrix.OUTPUT / "runs/matrix-local")
        acquire = validator["acquire_run_lock"]
        calls = []

        def observe(stage):
            with self.assertRaises(RuntimeError):
                acquire(lane)
            calls.append(stage)

        def prepare(*, prepare_only):
            self.assertTrue(prepare_only)
            observe("prepare")
            root.mkdir(exist_ok=True)

        def verify(path, *args):
            self.assertEqual(path, root)
            observe("verify")

        validator.update(OUTPUT=lane, SNAPSHOT=root, run_locked=prepare)
        with patch.dict(os.environ, JAIT_RUST_VALIDATION_RUN=""), patch.object(
            matrix.runpy, "run_path", return_value=validator
        ) as load, patch.object(matrix, "run", side_effect=verify):
            self.invoke("--refresh")
            self.assertEqual(load.call_args.kwargs["init_globals"]["SNAPSHOT_LABEL"], "matrix-local")
            self.invoke("--refresh", "matrix-local")
            self.invoke("--frozen", "matrix-local")
            self.assertEqual(calls, ["prepare", "verify"] * 2 + ["verify"])
            with acquire(lane), self.assertRaises(RuntimeError):
                self.invoke("--refresh")
            self.assertEqual(len(calls), 5)
            root.rename(lane / "saved")
            root.symlink_to(lane / "saved")
            with self.assertRaises(ValueError):
                self.invoke("--refresh")

    def test_refresh_respects_configured_lane_only_when_unnamed(self):
        # Stop just before a real checkout would be opened.
        with patch.dict(os.environ, JAIT_RUST_VALIDATION_RUN="node-edits"), patch.object(
            matrix.runpy, "run_path", side_effect=RuntimeError("selected")
        ) as load, patch.object(matrix, "run") as run:
            for args, expected in [(("--refresh",), "node-edits"), (("--refresh", "explicit"), "explicit"),
                                   (("--frozen", "known"), "known")]:
                with self.assertRaisesRegex(RuntimeError, "selected"):
                    self.invoke(*args)
                self.assertEqual(load.call_args.kwargs["init_globals"]["SNAPSHOT_LABEL"], expected)
            self.invoke()
            self.assertEqual(run.call_args.args[0], matrix.ROOT)
            with patch.dict(os.environ, JAIT_RUST_VALIDATION_RUN="../escaped"), patch.object(
                sys, "stderr", StringIO()
            ), self.assertRaises(SystemExit):
                self.invoke("--refresh")
            self.assertEqual(load.call_count, 3)

    def test_refresh_rejects_bad_names_and_conflicting_modes(self):
        with patch.object(matrix, "run") as run, patch.object(sys, "stderr", StringIO()):
            for args in (("--refresh", "../outside"), ("--refresh", "--frozen", "old")):
                with self.assertRaises(SystemExit):
                    self.invoke(*args)
            run.assert_not_called()
            self.invoke()
            self.assertEqual(run.call_args.args[0], matrix.ROOT)

    def test_exact_case_and_exit_both_required(self):
        good = success("a::b")
        self.assertTrue(matrix.passed("a::b", 0, good))
        self.assertFalse(matrix.passed("a::b", 1, good))
        for bad in ["", good + good, good.replace("a::b", "a::bb"), good.replace("... ok", "... ignored"),
                    good.replace("1 passed", "0 passed"), good + "test result: FAILED\n"]:
            self.assertFalse(matrix.passed("a::b", 0, bad))

    def test_union_keeps_original_smoke_cases_and_deduplicates(self):
        smoke = matrix.case_list([], [])
        self.assertEqual(len(smoke), 6)
        floorplan = matrix.case_list(["floorplan"], [])
        self.assertGreaterEqual(len(floorplan), 19)
        both = matrix.case_list(["floorplan", "smoke"], [smoke[0], floorplan[0]])
        self.assertEqual(both, list(dict.fromkeys(floorplan + smoke)))
        for bad in [("../bin", "test"), ("binary_a", "--ignored")]:
            with self.assertRaises(ValueError):
                matrix.case_list([], [bad])

    def test_concurrent_cases_share_neither_results_nor_logs(self):
        barrier = threading.Barrier(2, timeout=5)
        cases = [("binary_a", "first"), ("binary_a", "second")]

        def execute(cmd, stdout, **kwargs):
            barrier.wait()
            stdout.write(success(cmd[1]).encode())
            return sp.CompletedProcess(cmd, int(cmd[1] == "second"))

        with patch.object(matrix.sp, "run", execute), redirect_stdout(StringIO()):
            rows = matrix.run_cases(cases, 2, lambda *case: list(case), self.work, self.work)
        self.assertEqual([r["passed"] for r in rows], [True, False])
        self.assertNotEqual(rows[0]["log"], rows[1]["log"])
        for row in rows:
            self.assertEqual((self.work / row["log"]).read_text(), success(row["name"]))

    def test_changed_binary_and_unexpected_file_fail(self):
        folder = self.work / "bin"
        folder.mkdir()
        binary = folder / "test"
        binary.write_bytes(b"before")
        hashes = {"test": matrix.digest(binary)}
        matrix.verify_copies(self.work, hashes)
        binary.write_bytes(b"after")
        with self.assertRaises(ValueError):
            matrix.verify_copies(self.work, hashes)
        binary.write_bytes(b"before")
        (folder / "other").touch()
        with self.assertRaises(ValueError):
            matrix.verify_copies(self.work, hashes)

    def private_batch(self, base):
        task = base / "disposable/matrix-binaries-12345678-1234-4234-8234-123456789abc"
        (task / "bin").mkdir(parents=True)
        for name in ("jait-gateway", "binary_a"):
            (task / "bin" / name).write_bytes(name.encode())
        return task

    @unittest.skipUnless(sys.platform == "linux", "the offline runner requires Linux")
    def test_release_only_after_success_and_verified_report(self):
        for result in ("pass", "fail", "report error"):
            with self.subTest(result=result):
                base = self.work / result
                output = base / "evidence"
                task = self.private_batch(base)
                output.mkdir()
                source = base / "input"
                source.write_text("unchanged")
                hashes = {"input": matrix.digest(source)}
                copies = {p.name: matrix.digest(p) for p in (task / "bin").iterdir()}
                (task / "build-stats.json").write_text('{"shared":true}')
                write = Path.write_text

                def publish(path, text, *args, **kwargs):
                    if path.name == "report.json" and json.loads(text)["verified"]:
                        self.assertTrue((task / "bin/jait-gateway").exists())
                        if result == "report error":
                            raise OSError("publication failed")
                    return write(path, text, *args, **kwargs)

                def cases(rows, workers, command, evidence, work):
                    (evidence / "case.log").write_text("case output")
                    return [dict(name="example", passed=result != "fail")]

                with (patch.object(matrix, "ART", base), patch.object(matrix, "OUTPUT", output),
                      patch.object(matrix, "inputs", return_value=(hashes, None)),
                      patch.object(matrix, "review_check", return_value={"stale": []}),
                      patch.object(matrix, "build", return_value=copies),
                      patch.object(matrix, "isolated_command", return_value=("image", None)),
                      patch.object(matrix, "run_cases", cases), patch.object(Path, "write_text", publish),
                      redirect_stdout(StringIO())):
                    if result == "pass":
                        matrix.run(base, task, [("binary_a", "example")], 1)
                    else:
                        with self.assertRaisesRegex(ValueError if result == "fail" else OSError,
                                                    "failed cases|publication failed"):
                            matrix.run(base, task, [("binary_a", "example")], 1)
                evidence, = output.iterdir()
                report = json.loads((evidence / "report.json").read_text())
                self.assertEqual(report["verified"], result == "pass")
                self.assertEqual(report["binaries"], copies)
                self.assertEqual((evidence / "case.log").read_text(), "case output")
                self.assertEqual((evidence / "inputs.sha256").read_bytes(), (task / "inputs.sha256").read_bytes())
                self.assertEqual(source.read_text(), "unchanged")
                self.assertEqual({p.name for p in (task / "bin").iterdir()},
                                 set() if result == "pass" else set(copies))

    @unittest.skipUnless(sys.platform == "linux", "the offline runner requires Linux")
    def test_release_skips_protected_changed_or_unmanaged_copies(self):
        for condition in ("pin", "git", "linked pin", "link", "changed", "extra", "outside", "error"):
            with self.subTest(condition=condition):
                base = self.work / condition
                task = self.private_batch(base)
                folder = task / "bin"
                hashes = {p.name: matrix.digest(p) for p in folder.iterdir()}
                checked = matrix.verify_copies(task, hashes)
                if condition in ("pin", "git"):
                    (task / "tmp").mkdir()
                    (task / "tmp" / (".keep" if condition == "pin" else ".git")).touch()
                elif condition == "linked pin":
                    (task / "tmp").mkdir()
                    (task / "tmp/.keep").symlink_to(base, target_is_directory=True)
                elif condition == "link":
                    folder.rename(base / "saved")
                    folder.symlink_to(base / "saved")
                elif condition == "changed":
                    (folder / "binary_a").write_bytes(b"replacement")
                elif condition == "extra":
                    (folder / "notes").touch()
                with patch.object(matrix, "ART", self.work if condition == "outside" else base):
                    if condition == "error":
                        with patch.object(os, "unlink", side_effect=PermissionError()), patch.object(sys, "stderr", StringIO()):
                            matrix.release_verified_copies(task, checked)
                    else:
                        matrix.release_verified_copies(task, checked)
                self.assertTrue(all((folder / name).is_file() for name in hashes))

    def test_rejects_escaping_and_ambiguous_snapshot_entries(self):
        (self.work / "link").symlink_to(self.work)
        for key in ["../escape", "/absolute", "ok\nbad", ".env", ".git/config", "link/input"]:
            with self.assertRaises(ValueError):
                list(matrix.checked_lines(self.work, {key: "0" * 64}))

    def test_unrecorded_source_invalidates_snapshot(self):
        matrix.verify_tree(self.work, {})
        extra = self.work / matrix.GATEWAY / "src/added.rs"
        extra.parent.mkdir(parents=True)
        extra.touch()
        with self.assertRaisesRegex(ValueError, "added.rs"):
            matrix.verify_tree(self.work, {})

    def test_literal_rust_includes_are_tracked_across_workspace_boundaries(self):
        # Resolve literal paths lexically without opening their targets.
        include = re.compile(r'\binclude(?:_bytes|_str)?!\(\s*"([^"]+)"')
        files = set(matrix.tree_files(matrix.ROOT))
        tracked = files.union(matrix.EMBEDDED_INPUTS)
        missing = set()
        for source in files:
            if source.suffix == ".rs":
                for value in include.findall((matrix.ROOT / source).read_text()):
                    path = Path(os.path.normpath(source.parent / value))
                    if path not in tracked:
                        missing.add(str(path))
        self.assertEqual(missing, set())

    def test_external_assets_change_live_hashes_and_cannot_appear_unrecorded(self):
        for path in (*matrix.EMBEDDED_INPUTS, Path(matrix.REVIEWS),
                     matrix.GATEWAY / "Cargo.toml", matrix.GATEWAY / "Cargo.lock", matrix.GATEWAY / "run.mjs"):
            target = self.work / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(b"fixture")
        with patch.object(matrix, "ROOT", self.work), patch.object(matrix, "review_drift"):
            before, _ = matrix.inputs(self.work, [])
            asset = Path("packages/gateway/src/services/agent-work.json")
            (self.work / asset).write_bytes(b"new")
            after, _ = matrix.inputs(self.work, [])
        self.assertNotEqual(before[str(asset)], after[str(asset)])
        matrix.verify_tree(self.work, after)
        (self.work / asset).unlink()
        with self.assertRaisesRegex(ValueError, "agent-work.json"):
            matrix.verify_tree(self.work, after)
        (self.work / asset).symlink_to(self.work / matrix.REVIEWS)
        with self.assertRaisesRegex(ValueError, "agent-work.json"):
            matrix.verify_tree(self.work, after)
        (self.work / asset).unlink()
        (self.work / asset).write_bytes(b"new")
        del after[str(asset)]
        with self.assertRaisesRegex(ValueError, "agent-work.json"):
            matrix.verify_tree(self.work, after)

    def test_timeout_stops_only_the_disposable_container(self):
        def execute(cmd, **kwargs):
            if "kill" not in cmd:
                Path(cmd[cmd.index("--cidfile")+1]).write_text("a" * 64)
                raise sp.TimeoutExpired(cmd, 180)

        with patch.object(matrix.sp, "run", side_effect=execute) as run, redirect_stdout(StringIO()):
            rows = matrix.run_cases([("binary_a", "first")], 1, lambda *_: matrix.DOCKER + ["run"],
                                    self.work, self.work)
        self.assertFalse(rows[0]["passed"])
        self.assertEqual(run.call_args.args[0], matrix.DOCKER + ["kill", "a" * 64])

    def test_pr_commands_are_private_pinned_and_case_specific(self):
        (self.work / "bin").mkdir()
        git = self.work / "git"
        git.write_bytes(b"fixture")
        base = matrix.GATEWAY / "tests/fixtures/offline-commands"
        hashes = {str(base / folder / name): matrix.digest(matrix.ROOT / base / folder / name)
                  for folder in ("pr-conflict", "pr-stacked") for name in ("git", "gh")}
        self.assertEqual(len(matrix.PR_COMMANDS), 2)
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(matrix.ROOT, self.work, hashes, git_digest=matrix.digest(git))
        for (suite, name), folder in matrix.PR_COMMANDS.items():
            self.assertIn((suite, name), matrix.GIT_REQUIRED)
            cmd = command(suite, name)
            self.assertEqual(cmd[-2:], ["--exact", name])
            self.assertIn(f"JAIT_TEST_PR_COMMANDS={matrix.ROOT / base / folder}", cmd)
            self.assertEqual(cmd[cmd.index("--network") + 1], "none")
            self.assertTrue(all("noexec,nosuid,nodev" in cmd[i+1] for i,v in enumerate(cmd) if v == "--tmpfs"))
            mounts = [cmd[i+1] for i,v in enumerate(cmd) if v == "--mount"]
            self.assertTrue(all(m.endswith(",readonly") for m in mounts))
            for helper in ("git", "git-upload-pack", "git-receive-pack"):
                self.assertIn(f"type=bind,source={git},destination=/usr/bin/{helper},readonly", mounts)
            for other in (command(suite + "_other", name), command(suite, name + "_other")):
                self.assertFalse(any(v.startswith("JAIT_TEST_PR_COMMANDS=") or
                                     "destination=/usr/bin/git-" in v for v in other))
            for file in ("git", "gh"):
                path = self.work / folder / file
                self.assertEqual(matrix.digest(path), hashes[str(base / folder / file)])
                path.chmod(0o700)
                with self.assertRaises(ValueError):
                    command(suite, name)
                original = path.read_bytes()
                path.write_bytes(b"changed")
                path.chmod(0o500)
                with self.assertRaises(ValueError):
                    command(suite, name)
                path.chmod(0o700)
                path.write_bytes(original)
                path.chmod(0o500)
                command(suite, name)

    def test_exact_loopback_cases(self):
        (self.work / "bin").mkdir()
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(self.work, self.work, {})
        for suite, name in [
            ("application_mounts", "team_rooms_are_stored_per_user_and_authenticated"),
            ("browser_screenshot_mounts", "screenshot_is_auth_gated_project_scoped_and_image_only"),
            ("mobile_consent_decisions", "mobile_decisions_resolve_pending_consent_for_the_session_owner_only"),
            ("preview_file_mounts", "dev_file_and_preview_file_are_scoped_to_owned_projects"),
            ("secret_input_requests", "secret_prompts_are_answered_and_cancelled_by_their_owner_only"),
            ("session_unread_count", "unread_count_is_owner_scoped_and_clears_when_viewed"),
        ]:
            with self.subTest(suite=suite):
                self.assertEqual(matrix.case_list([], [(suite, name)]), [(suite, name)])
                for bad in [(suite + "_other", name), (suite, name + "_other"), (suite, "mod::" + name)]:
                    with self.assertRaises(ValueError):
                        matrix.case_list([], [bad])
                cmd = command(suite, name)
                self.assertEqual(cmd[-2:], ["--exact", name])
                self.assertEqual(cmd[cmd.index("--network") + 1], "none")
                self.assertIn("--read-only", cmd)
                mounts = [cmd[i + 1] for i, arg in enumerate(cmd) if arg == "--tmpfs"]
                self.assertTrue(all("mode=0700,noexec,nosuid,nodev" in m for m in mounts))
                self.assertEqual(any(m.startswith(str(self.work / ".jait/artifacts/mounts") + ":")
                                     for m in mounts), suite == "application_mounts")
                self.assertIn(f"TMPDIR={self.work}/.jait/artifacts/disposable", cmd)
                self.assertTrue(all(cmd[i + 1].endswith(",readonly")
                                    for i, arg in enumerate(cmd) if arg == "--mount"))

    def test_loopback_worker_accepts_only_named_targets(self):
        crate = self.work / "packages/gateway-rust"
        crate.mkdir(parents=True)
        runner = crate / "run.mjs"
        runner.write_text('''
import { mkdirSync, writeFileSync } from 'node:fs';
const dir = '.jait/artifacts/gateway-rust-target/debug/';
mkdirSync(dir, {recursive:true});
const suites = process.argv.flatMap((arg, i) => arg === '--test' ? [process.argv[i + 1]] : []);
for (const name of ['jait-gateway', ...suites]) {
  writeFileSync(dir + name, name);
  console.log(JSON.stringify({reason:'compiler-artifact', executable:dir+name,
    target:{name,kind:[name === 'jait-gateway' ? 'bin' : 'test']}}));
}
''')
        checks = self.work / "inputs.sha256"
        checks.write_text(f"{matrix.digest(runner)}  {runner}\n")
        env = dict(os.environ, JAIT_DISPOSABLE_DIR=str(self.work), JAIT_RUST_BUILD_QUEUE_ROOT=str(self.work),
                   JAIT_MATRIX_INPUTS_SHA256=matrix.digest(checks))
        env.pop("JAIT_RUST_BUILD_QUEUE_HELD", None)
        args = ["node", matrix.HERE / "matrix-build.mjs"]
        bad = sp.run([*args, "application_mounts_other"], cwd=self.work, env=env, capture_output=True, timeout=10)
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn(b"Invalid matrix suites", bad.stderr)
        self.assertFalse((self.work / "bin").exists())
        good = sp.run([*args, *matrix.LOOPBACK_CASES], cwd=self.work, env=env, capture_output=True, timeout=10)
        self.assertEqual(good.returncode, 0, good.stderr)
        for suite in matrix.LOOPBACK_CASES:
            self.assertEqual((self.work / "bin" / suite).read_text(), suite)

    def test_preview_mounts_only_checked_copies_for_exact_case(self):
        (self.work / "bin").mkdir()
        base = self.work / "preview"
        base.mkdir()
        shared = Path("/usr/lib/libfixture.so")
        source = self.work / "source"
        source.write_bytes(b"fixture")
        preview = {"files": {}, "mounts": {"lib-0": str(shared), "python3": "/usr/bin/python3",
                                          "helper": str(self.work / matrix.PREVIEW_HELPER)}}
        for name in preview["mounts"]:
            copy = base / name
            shutil.copyfile(source, copy)
            copy.chmod(0o555)
            preview["files"][name] = [str(source), matrix.digest(copy)]
        image = "sha256:" + "0" * 64
        listing = f"    libfixture.so => {shared} (0x1234)"
        with patch.object(matrix.sp, "check_output", side_effect=[image, listing]), patch.object(
            matrix.shutil, "copy", side_effect=lambda src, dst: shutil.copyfile(source, dst)
        ):
            _, command = matrix.isolated_command(self.work, self.work, {}, preview=preview)
        suite, case = matrix.PREVIEW_CASE
        normal = command(suite, case + "_other")
        self.assertFalse(any(str(base) in arg or "JAIT_PREVIEW_TEST_ARTIFACTS" in arg for arg in normal))
        cmd = command(suite, case)
        self.assertEqual(cmd[cmd.index("--network") + 1], "none")
        self.assertIn("--read-only", cmd)
        short = matrix.ART / "disposable"
        self.assertIn(f"JAIT_PREVIEW_TEST_ARTIFACTS={short}", cmd)
        self.assertTrue(any(arg.startswith(f"{short}:") and "mode=0700,noexec,nosuid,nodev" in arg for arg in cmd))
        for name, dest in preview["mounts"].items():
            mounts = [arg for arg in cmd if f",destination={dest}," in arg]
            self.assertEqual(mounts, [f"type=bind,source={base / name},destination={dest},readonly"])
        extra = base / "unexpected.py"
        extra.write_text("changed")
        with self.assertRaises(ValueError):
            command(suite, case)
        extra.unlink()
        helper = base / "helper"
        helper.chmod(0o755)
        with self.assertRaises(ValueError):
            command(suite, case)
        helper.write_bytes(b"changed")
        helper.chmod(0o555)
        with self.assertRaises(ValueError):
            command(suite, case)
        self.assertEqual(command(suite, "other")[:-1], normal[:-1])

    def test_isolation_and_pinned_local_image(self):
        (self.work / "bin").mkdir()
        image = "sha256:" + "0" * 64
        with patch.object(matrix.sp, "check_output", side_effect=[image, ""]):
            _, command = matrix.isolated_command(self.work, self.work, {})
        cmd = command("binary_a", "name")
        self.assertEqual(cmd[-3:], [image, "--exact", "name"])
        for flag in ["--pull=never", "--read-only", "--cap-drop=ALL", "no-new-privileges", "--rm"]:
            self.assertIn(flag, cmd)
        self.assertEqual(cmd[cmd.index("--network") + 1], "none")
        self.assertEqual(cmd.count("--tmpfs"), 3)
        self.assertTrue(all(cmd[i+1].endswith(",readonly") for i, v in enumerate(cmd) if v == "--mount"))

    def test_exact_suite_directories_replace_only_the_unused_mount(self):
        (self.work / "bin").mkdir()
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(self.work, self.work, {})
        for suite, expected in {
            "binary_assistant_profiles": "binary-assistant-profile-tests",
            "binary_network_security_routes": "binary-net-store-tests",
            "binary_project_repository_assignment": "binary-project-repository-tests",
            "binary_providers_routes": "binary-providers-tests",
            "binary_repo_proposals_routes": "binary-proposals-tests",
            "binary_secrets_routes": "binary-secrets-tests",
            "binary_skills_discovery": "binary-skills-tests",
            "binary_terminals_routes": "binary-terminals-tests",
        }.items():
            for target, directory in [(suite, expected), (suite + "_other", suite.replace("_", "-") + "-other-tests")]:
                with self.subTest(target=target):
                    cmd = command(target, "example")
                    self.assertEqual(cmd[cmd.index("--network") + 1], "none")
                    self.assertIn("--read-only", cmd)
                    mounts = [cmd[i + 1] for i, flag in enumerate(cmd) if flag == "--tmpfs"]
                    self.assertEqual(len(mounts), 3)
                    self.assertEqual({Path(m.split(":")[0]) for m in mounts}, {
                        self.work / ".jait/artifacts" / name
                        for name in ["disposable", "binary-sessions-projects-tests", directory]
                    })
                    for mount in mounts:
                        self.assertTrue({"mode=0700", "noexec", "nosuid", "nodev", "size=128m"}
                                        <= set(mount.split(":")[1].split(",")))

    def test_offline_probes_are_read_only_and_case_specific(self):
        (self.work / "bin").mkdir()
        hashes = {}
        image = "sha256:" + "0" * 64
        with patch.object(matrix.sp, "check_output", side_effect=[image, ""]):
            _, command = matrix.isolated_command(self.work, self.work, hashes)
        for suite, case, filename, key in [
            ("binary_ws_messages", "node_update_apply_checks_authority_and_correlates_replies_through_the_binary",
             "npm", "JAIT_TEST_NODE_UPDATE_NPM"),
            ("binary_boot_services", "boot_services_plugins_graphify_sandbox_and_mcp_run_through_the_binary",
             "graphify", "JAIT_TEST_GRAPHIFY"),
            ("binary_code_graph", "owner_index_builds_the_graph_through_the_binary",
             "graph-extractor", "JAIT_TEST_GRAPH_EXTRACTOR"),
            ("binary_coverage_100_batch2", "network_ssh_test_and_deploy_enforce_scope_and_work_through_the_binary",
             "fake-ssh", "JAIT_TEST_FAKE_SSH"),
            ("binary_coverage_100_batch1", "provider_account_lifecycle_opencode_go_and_codex_reset_credit_through_the_binary",
             "codex-stub", "JAIT_TEST_RESET_CREDIT_STUB"),
            ("binary_skills_discovery", "skill_tool_install_executes_npm_and_refreshes_bin_cache_through_the_binary",
             "skills/npm", "JAIT_TEST_SKILL_NPM"),
            ("binary_profiles_and_services", "browser_profiles_use_pinned_docker_and_reclaim_owned_sessions_through_the_binary",
             "profile-docker", "JAIT_TEST_PROFILE_DOCKER"),
            ("binary_misc_routes", "update_check_reads_registry_version_through_the_binary",
             "registry/npm", "JAIT_TEST_REGISTRY_NPM"),
            ("binary_misc_routes", "maintenance_run_executes_checks_persists_runs_and_creates_proposed_fix_plan",
             "bun", "JAIT_TEST_MAINTENANCE_BUN"),
        ]:
            relative = matrix.GATEWAY / "tests/fixtures/offline-commands" / filename
            source = self.work / relative
            source.parent.mkdir(parents=True, exist_ok=True)
            source.write_bytes(b"fixture")
            hashes[str(relative)] = matrix.digest(source)
            for pair in [(suite, "other"), ("binary_other", case)]:
                self.assertNotIn("offline-commands", " ".join(command(*pair)))
            source.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "Offline command fixture changed"):
                command(suite, case)
            source.write_bytes(b"fixture")
            cmd = command(suite, case)
            self.assertIn(f"type=bind,source={self.work / filename},destination={source},readonly", cmd)
            self.assertIn(f"{key}={source}", cmd)
            self.assertEqual(sum("offline-commands" in part for part in cmd), 2)
            self.assertEqual(cmd[cmd.index("--network") + 1], "none")
            self.assertTrue(all("noexec" in cmd[i+1] for i, flag in enumerate(cmd) if flag == "--tmpfs"))

        # Both tests ask for npm, but must never share command bytes.
        self.assertNotEqual(self.work.joinpath("npm").stat().st_ino,
                            self.work.joinpath("registry/npm").stat().st_ino)

    def test_only_the_plugin_lifecycle_gets_the_image_node_launcher(self):
        (self.work / "bin").mkdir()
        relative = matrix.GATEWAY / "tests/fixtures/offline-commands/plugin-node"
        source = self.work / relative
        source.parent.mkdir(parents=True)
        launcher = b'#!/bin/sh\nexec /usr/local/bin/node "$@"\n'
        self.assertEqual((matrix.ROOT / relative).read_bytes(), launcher)
        source.write_bytes(launcher)
        hashes = {str(relative): matrix.digest(source)}
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(self.work, self.work, hashes)

        suite = "binary_misc_routes"
        case = "plugin_records_are_discovered_configured_disabled_and_uninstalled_through_binary"
        for pair in [(suite, "other"), ("binary_other", case)]:
            self.assertNotIn("/usr/bin/node", " ".join(command(*pair)))
        source.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Offline command fixture changed"):
            command(suite, case)
        source.write_bytes(launcher)
        cmd = command(suite, case)
        copy = self.work / "plugin-node"
        self.assertEqual(copy.read_bytes(), launcher)
        self.assertEqual(copy.stat().st_mode & 0o777, 0o500)
        self.assertEqual([arg for arg in cmd if "/usr/bin/node" in arg],
                         [f"type=bind,source={copy},destination=/usr/bin/node,readonly"])
        self.assertEqual(cmd[cmd.index("--network") + 1], "none")
        self.assertIn("--read-only", cmd)
        self.assertIn("--pull=never", cmd)
        self.assertTrue(all("noexec" in cmd[i+1] for i, flag in enumerate(cmd) if flag == "--tmpfs"))
        copy.chmod(0o700)
        with self.assertRaisesRegex(ValueError, "Offline command fixture changed"):
            command(suite, case)
        copy.write_bytes(b"changed")
        copy.chmod(0o500)
        with self.assertRaisesRegex(ValueError, "Offline command fixture changed"):
            command(suite, case)

    def test_provider_versions_have_separate_commands(self):
        (self.work / "bin").mkdir()
        hashes = {}
        image = "sha256:" + "0" * 64
        with patch.object(matrix.sp, "check_output", side_effect=[image, ""]):
            _, command = matrix.isolated_command(self.work, self.work, hashes)
        suite = "binary_providers_routes"
        for name, folder, files in [
            ("configured_acp_agent_managed_auth_status_through_the_binary", "acp-status", ["codex", "claude", "signed-in-acp", "plain-acp"]),
            ("acp_provider_login_and_logout_through_the_binary", "acp-login", ["codex", "claude", "codex-acp", "claude-acp", "browser-acp", "plain-acp"]),
            ("local_provider_cli_update_through_the_binary", "provider-install", ["npm", "codex"]),
            ("provider_update_checks_background_service_populates_and_refreshes_provider_updates",
             "provider-version", ["codex"]),
        ]:
            base = matrix.GATEWAY / "tests/fixtures/offline-commands" / folder
            directory = self.work / base
            directory.mkdir(parents=True)
            for filename in files:
                source = directory / filename
                source.write_text(folder)
                hashes[str(base / filename)] = matrix.digest(source)
            for pair in [(suite, name + "_other"), ("binary_other", name)]:
                other = " ".join(command(*pair))
                self.assertNotIn("offline-commands", other)
                self.assertNotIn("JAIT_TEST_PROVIDER_COMMANDS", other)
            cmd = command(suite, name)
            self.assertIn(f"JAIT_TEST_PROVIDER_COMMANDS={directory}", cmd)
            mounts = [part for part in cmd if part.startswith("type=bind") and "offline-commands" in part]
            self.assertEqual(mounts, [
                f"type=bind,source={self.work / folder / f},destination={directory / f},readonly"
                for f in files
            ])
            for filename in files:
                source = directory / filename
                source.write_text("changed")
                with self.assertRaisesRegex(ValueError, "Offline command fixture changed"):
                    command(suite, name)
                source.write_text(folder)
            staged = self.work / folder / "codex"
            staged.chmod(0o700)
            staged.write_text("changed")
            staged.chmod(0o500)
            with self.assertRaisesRegex(ValueError, "Offline command fixture changed"):
                command(suite, name)

    def test_git_is_separate_and_only_mounted_for_exact_worktree_cases(self):
        (self.work / "bin").mkdir()
        fixture = self.work / "git"
        fixture.write_bytes(b"fixture")
        digest = matrix.digest(fixture)
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]) as run:
            _, command = matrix.isolated_command(self.work, self.work, {}, git_digest=digest)
            self.assertIn(fixture, run.call_args.args[0])
        self.assertEqual(len(matrix.GIT_CASES), 2)
        for suite, name in matrix.GIT_CASES:
            cmd = command(suite, name)
            self.assertIn(f"type=bind,source={fixture},destination=/usr/bin/git,readonly", cmd)
            self.assertIn("GIT_CONFIG_NOSYSTEM=1", cmd)
            self.assertEqual(cmd[cmd.index("--network") + 1], "none")
            for pair in [(suite, "other"), ("binary_other", name)]:
                self.assertNotIn("/usr/bin/git", " ".join(command(*pair)))
        matrix.verify_copies(self.work, {})
        fixture.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "changed Git fixture"):
            command(suite, name)
        with patch.object(matrix.sp, "check_output", return_value="sha256:" + "0" * 64):
            with self.assertRaisesRegex(ValueError, "changed before library discovery"):
                matrix.isolated_command(self.work, self.work, {}, git_digest=digest)

    def test_git_route_fixture_is_limited_to_reviewed_local_cases(self):
        (self.work / "bin").mkdir()
        fixture = self.work / "git"
        fixture.write_bytes(b"fixture")
        digest = matrix.digest(fixture)
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(self.work, self.work, {}, git_digest=digest)
        expected = {
            ("binary_coverage_100_batch2", "plan_runs_dag_claims_verification_and_resume_through_the_binary"),
            ("binary_git_commit_message", "generate_commit_message_uses_the_owners_model_through_the_binary"),
            ("binary_git_routes", "git_routes_operate_on_owned_repositories_through_the_binary"),
            ("binary_git_routes", "git_worktree_routes_create_and_remove_sibling_worktrees_through_the_binary"),
            ("binary_plan_run_privacy", "plan_run_reads_prevent_storage_without_changing_the_saved_run"),
            ("binary_plans_routes", "plan_integration_reports_owned_local_review_branch_through_the_binary"),
            ("binary_plans_routes", "worker_acp::plan_tools_supervised_acp_writes_only_after_owner_consent_and_revokes_changed_profiles"),
            ("binary_profiles_and_services", "project_check::persona_self_check_runs_assigned_project_once_after_a_historical_block"),
            ("binary_repos", "stage_option_like_filename_does_not_stage_other_files"),
            ("binary_session_routes", "plan_run_apply_and_cleanup_work_through_the_binary"),
            ("binary_session_routes", "session_loop_checks_plan_and_retry_tool_work_through_the_binary"),
            ("binary_repo_proposals_routes", "repository_todos_and_proposal_aliases_are_owner_scoped"),
        }
        for suite, name in sorted(expected):
            with self.subTest(suite=suite, name=name):
                cmd = command(suite, name)
                self.assertIn(f"type=bind,source={fixture},destination=/usr/bin/git,readonly", cmd)
                self.assertIn("GIT_CONFIG_NOSYSTEM=1", cmd)
                self.assertEqual(cmd[cmd.index("--network") + 1], "none")
                self.assertIn("--read-only", cmd)
                for flag, value in zip(cmd, cmd[1:]):
                    if flag == "--tmpfs":
                        self.assertIn("noexec,nosuid,nodev", value)
                for pair in [(suite, name + "_other"), (suite + "_other", name)]:
                    other = command(*pair)
                    self.assertNotIn("/usr/bin/git", " ".join(other))
                    self.assertNotIn("GIT_CONFIG_NOSYSTEM=1", other)
        self.assertEqual(matrix.GIT_REQUIRED, matrix.GIT_CASES | expected | {
            ("binary_coverage_100_batch1", "pull_request_conflict_resolution_through_the_binary"),
            ("binary_coverage_100_batch1b",
             "git_stacked_action_commit_push_pr_commit_flow_and_thread_create_pr_through_the_binary"),
            ("binary_git_routes", "github_forge_routes_use_the_owner_token_after_network_consent_through_the_binary"),
            ("binary_git_routes", "git_fetch_and_pull_require_destination_consent_through_the_binary"),
        })
        fixture.write_bytes(b"changed")
        for pair in expected:
            with self.assertRaisesRegex(ValueError, "changed Git fixture"):
                command(*pair)

    def test_git_consent_commands_are_read_only_and_exact(self):
        (self.work / "bin").mkdir()
        fixture = self.work / "git"
        fixture.write_bytes(b"fixture")
        hashes = {}
        suite = "binary_git_routes"
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(self.work, self.work, hashes, git_digest=matrix.digest(fixture))
        for name, file in [
            ("github_forge_routes_use_the_owner_token_after_network_consent_through_the_binary", "forge/gh"),
            ("git_fetch_and_pull_require_destination_consent_through_the_binary", "network/git"),
        ]:
            relative = matrix.GATEWAY / "tests/fixtures/offline-commands" / file
            source = self.work / relative
            source.parent.mkdir(parents=True)
            source.write_text(file)
            hashes[str(relative)] = matrix.digest(source)
            for pair in [(suite, name + "_other"), ("binary_other", name)]:
                other = " ".join(command(*pair))
                self.assertNotIn("offline-commands", other)
                self.assertNotIn("/usr/bin/git", other)
                self.assertNotIn("JAIT_TEST_GIT_CONSENT_COMMAND", other)
            cmd = command(suite, name)
            self.assertIn(f"type=bind,source={fixture},destination=/usr/bin/git,readonly", cmd)
            self.assertIn(f"type=bind,source={self.work / file},destination={source},readonly", cmd)
            self.assertIn(f"JAIT_TEST_GIT_CONSENT_COMMAND={source}", cmd)
            self.assertEqual(sum("offline-commands" in part for part in cmd), 2)
            self.assertEqual(cmd[cmd.index("--network") + 1], "none")
            self.assertIn("--read-only", cmd)
            self.assertTrue(all("noexec" in cmd[i+1] for i, flag in enumerate(cmd) if flag == "--tmpfs"))
            source.write_text("changed")
            with self.assertRaisesRegex(ValueError, "Offline command fixture changed"):
                command(suite, name)
            source.write_text(file)
        fixture.write_bytes(b"changed")
        for pair in matrix.GIT_CONSENT_COMMANDS:
            with self.assertRaisesRegex(ValueError, "changed Git fixture"):
                command(*pair)

    def test_voice_reference_is_scoped_to_the_two_transcription_cases(self):
        (self.work / "bin").mkdir()
        bundle = self.work / "voice-reference.mjs"
        bundle.write_text("fixture")
        voice = {"bundle": matrix.digest(bundle), "dependencies": {}}
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(self.work, self.work, {}, voice=voice)
        target = self.work / matrix.GATEWAY / bundle.name
        for suite, name in matrix.VOICE_CASES:
            args = command(suite, name)
            self.assertIn(f"type=bind,source={bundle},destination={target},readonly", args)
            self.assertIn(f"JAIT_TEST_VOICE_REFERENCE={target}", args)
            self.assertEqual(args[args.index("--network") + 1], "none")
            self.assertNotIn("node_modules", " ".join(args))
            for other in [(suite, name + "_other"), ("binary_other", name)]:
                self.assertNotIn("voice-reference.mjs", " ".join(command(*other)))
        bundle.write_text("changed")
        with self.assertRaisesRegex(ValueError, "changed transcription fixture"):
            command(suite, name)

    def test_voice_bundle_requires_the_real_implementations(self):
        hashes = {}
        for source in matrix.VOICE_INPUTS:
            path = self.work / source
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("fixture")
            hashes[str(source)] = matrix.digest(path)
        bundle = self.work / "voice-reference.mjs"
        bundle.write_text("fixture")
        meta = self.work / "voice-inputs.json"
        with patch.object(matrix.sp, "run") as build:
            meta.write_text(json.dumps({"inputs": {str(matrix.VOICE_ENTRY): {}}}))
            with self.assertRaisesRegex(ValueError, "Incomplete transcription bundle"):
                matrix.voice_reference(self.work, self.work, hashes)
            meta.write_text(json.dumps({"inputs": {**hashes, "other.ts": {}}}))
            with self.assertRaisesRegex(ValueError, "Unverified transcription source"):
                matrix.voice_reference(self.work, self.work, hashes)
            meta.write_text(json.dumps({"inputs": hashes}))
            voice = matrix.voice_reference(self.work, self.work, hashes)
            self.assertIn("--no-install", build.call_args.args[0])
            self.assertIn("--no-env-file", build.call_args.args[0])
            self.assertNotIn("HOME", build.call_args.kwargs["env"])
            matrix.verify_voice(self.work, voice)
            (self.work / matrix.VOICE_ENTRY).write_text("changed")
            with self.assertRaisesRegex(ValueError, "changed transcription source"):
                matrix.voice_reference(self.work, self.work, hashes)

    def test_cloud_certificate_is_read_only_and_case_specific(self):
        suite = "binary_providers_routes"
        name = "ollama_cloud_credentials_are_verified_before_saving_through_the_binary"
        (self.work / "bin").mkdir()
        relative = matrix.GATEWAY / "tests/fixtures/ollama-tls/ca.pem"
        source = self.work / relative
        source.parent.mkdir(parents=True)
        source.write_bytes(b"fixture")
        hashes = {str(relative): matrix.digest(source)}
        with patch.object(matrix.sp, "check_output", side_effect=["sha256:" + "0" * 64, ""]):
            _, command = matrix.isolated_command(self.work, self.work, hashes)
        for pair in [(suite, name + "_other"), ("binary_other", name)]:
            self.assertNotIn("ollama-tls", " ".join(command(*pair)))
        copy = self.work / "ollama-ca.pem"
        self.assertFalse(copy.exists())
        source.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Cloud test certificate changed"):
            command(suite, name)
        source.write_bytes(b"fixture")
        cmd = command(suite, name)
        self.assertIn(f"type=bind,source={copy},destination={source},readonly", cmd)
        self.assertEqual(copy.stat().st_mode & 0o777, 0o400)
        self.assertEqual(cmd[cmd.index("--network") + 1], "none")
        self.assertNotIn("SSL_CERT_FILE", " ".join(cmd))
        self.assertNotIn("server.pem", " ".join(cmd))

    def test_git_rejects_untrusted_sources(self):
        source = self.work / "unsafe"
        source.write_bytes(b"fixture")
        source.chmod(0o777)
        with patch.object(matrix, "Path", return_value=source):
            with self.assertRaisesRegex(ValueError, "Unsafe system Git"):
                matrix.copy_git(self.work)
        link = self.work / "link"
        link.symlink_to(source)
        with patch.object(matrix, "Path", return_value=link):
            with self.assertRaisesRegex(ValueError, "regular system Git"):
                matrix.copy_git(self.work)

    def test_floorplan_fixture_mount_matches_both_lookup_paths(self):
        skill_path = self.work / matrix.SKILL
        skill_path.mkdir(parents=True)
        asset = skill_path / "asset.js"
        asset.write_text("verified fixture")
        (self.work / "bin").mkdir()
        (self.work / "bin/binary_floorplan").touch()
        hashes = {str(matrix.SKILL / asset.name): matrix.digest(asset)}
        image = "sha256:" + "0" * 64
        with patch.object(matrix.sp, "check_output", side_effect=[image, ""]):
            _, command = matrix.isolated_command(self.work, self.work, hashes)
        cmd = command("binary_floorplan", "name")
        self.assertIn(f"type=bind,source={self.work / 'skill'},destination={skill_path},readonly", cmd)
        self.assertIn(f"JAIT_TEST_FLOORPLAN_SKILL_DIR={skill_path}", cmd)
        self.assertEqual(matrix.digest(self.work / "skill" / asset.name), matrix.digest(asset))

    @unittest.skipUnless(sys.platform == "linux", "the shared build lock is Linux-only")
    def test_copy_in_same_admission_as_build_and_detect_input_change(self):
        crate = self.work / "packages/gateway-rust"
        crate.mkdir(parents=True)
        check = self.work / "input"
        check.write_bytes(b"old")
        checks = self.work / "inputs.sha256"
        checks.write_text(f"{matrix.digest(check)}  {check}\n")
        (crate / "run.mjs").write_text("""
import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
if (process.env.OVERLAP) await new Promise(resolve => setTimeout(resolve, 600));
const lock = process.env.JAIT_RUST_BUILD_QUEUE_HELD;
if (spawnSync('flock', ['-n', lock, 'true']).status !== 1) process.exit(23);
const dir = '.jait/artifacts/gateway-rust-target/debug/';
mkdirSync(dir, {recursive:true});
console.log(JSON.stringify({reason:'build-script-executed'}));
console.log(JSON.stringify({reason:'compiler-artifact', fresh:true, executable:null}));
for (const name of ['jait-gateway', 'binary_a']) {
  writeFileSync(dir + name, name);
  console.log(JSON.stringify({reason:'compiler-artifact', fresh:name === 'binary_a', executable:dir+name,
    target:{name,kind:[name === 'jait-gateway' ? 'bin' : 'test']}}));
}
if (process.env.DRIFT) writeFileSync('input','changed');
""")
        env = dict(os.environ, JAIT_DISPOSABLE_DIR=str(self.work), JAIT_RUST_BUILD_QUEUE_ROOT=str(self.work))
        env.pop("JAIT_RUST_BUILD_QUEUE_HELD", None)
        env.pop("DRIFT", None)
        env["JAIT_MATRIX_INPUTS_SHA256"] = matrix.digest(checks)
        args = ["node", matrix.HERE / "matrix-build.mjs", "binary_a"]
        # Both requests arrive before the first publication. Each must own a
        # separate copy, and only one of them should have launched Cargo.
        jobs = []
        for name in ("left", "right"):
            directory = self.work / name
            directory.mkdir()
            shutil.copyfile(checks, directory / "inputs.sha256")
            jobs.append(sp.Popen(args, cwd=self.work, stdout=sp.PIPE, stderr=sp.PIPE,
                                 env=env | {"JAIT_DISPOSABLE_DIR": str(directory), "OVERLAP": "1"}))
        for job in jobs:
            output, error = job.communicate(timeout=10)
            self.assertEqual(job.returncode, 0, error)
            self.assertEqual(len(output.splitlines()), 2)
        copies = [self.work / name for name in ("left", "right")]
        self.assertEqual(sum((d / "build.jsonl").exists() for d in copies), 1)
        self.assertEqual(sum(bool(json.loads((d / "build-stats.json").read_text()).get("shared"))
                             for d in copies), 1)
        self.assertFalse((copies[0] / "bin/binary_a").samefile(copies[1] / "bin/binary_a"))
        result = sp.run(args, cwd=self.work, env=env, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.work / "bin/binary_a").read_text(), "binary_a")
        self.assertEqual(len(result.stdout.splitlines()), 2)
        stats = json.loads((self.work / "build-stats.json").read_text())
        self.assertEqual((stats["fresh"], stats["artifacts"]), (2, 3))
        self.assertGreaterEqual(stats["cargo_ms"], 0)
        (self.work / "build-stats.json").rename(self.work / "saved-stats.json")
        (self.work / "bin").rename(self.work / "saved")
        (self.work / "build.jsonl").rename(self.work / "saved.jsonl")
        result = sp.run(args, cwd=self.work, env=env | {"DRIFT": "1"}, capture_output=True, timeout=10)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, b"")
        self.assertIn(os.fsencode(check) + b": FAILED", result.stderr)


if __name__ == "__main__":
    unittest.main()
