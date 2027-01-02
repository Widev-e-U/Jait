#!/usr/bin/env python3
import contextlib
import fcntl
import importlib.util
import io
import json
import os
import random
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('retention', ROOT / 'scripts/artifact-retention.py')
r = importlib.util.module_from_spec(spec)
spec.loader.exec_module(r)


class RetentionTests(unittest.TestCase):
    def setUp(self):
        base = ROOT / '.jait/artifacts/retention-tests'
        base.mkdir(parents=True, exist_ok=True)
        self.root = Path(tempfile.mkdtemp(prefix='case-', dir=base))

    def tearDown(self):
        shutil.rmtree(self.root)

    def file(self, path, text='generated'):
        p = self.root / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        return p

    def age(self):
        old = time.time() - 10 * 86400
        for base, dirs, files in os.walk(self.root, topdown=False):
            for name in files + dirs:
                os.utime(Path(base) / name, (old, old), follow_symlinks=False)
        os.utime(self.root, (old, old))

    def cache(self, name):
        self.file(name + '/.rustc_info.json', json.dumps({'rustc_fingerprint': 42}))
        for item in ['.cargo-lock', 'deps/output', '.fingerprint/hash']:
            self.file(name + '/debug/' + item)
        return self.root / name / 'debug'

    def test_nested_workspace_respects_locks_pins_and_recent_files(self):
        nested = 'rust-migration/.jait/artifacts/'
        paths = {name: self.file(nested + 'disposable/' + name + '/cargo-target/out')
                 for name in ('expired', 'locked', 'recent', 'pinned')}
        report = self.file(nested + 'reports/result')
        self.file(nested + 'disposable/pinned/.keep')
        self.age()
        for path in paths.values():
            (path.parents[1] / '.retention.lock').touch()
        paths['recent'].touch()
        with (paths['locked'].parents[1] / '.retention.lock').open() as lock:
            fcntl.flock(lock, fcntl.LOCK_SH)
            r.clean_project(self.root, 7, False)
            self.assertTrue(paths['expired'].exists())
            r.clean_project(self.root, 7, True)
        self.assertFalse(paths.pop('expired').exists())
        self.assertTrue(all(path.exists() for path in [report, *paths.values()]))

    def test_driver_cleanup_keeps_reports_and_unknown_layouts(self):
        run = '12345678-1234-4234-8234-123456789abc'
        for group in ('source-review', 'contracts'):
            parent = self.root / group / run
            self.file(parent / 'report.json')
            for n in range(3):
                path = parent / ('driver-' + run[:-1] + str(n))
                for name in ('input.json', 'output.json', 'stderr.log', 'home/temp', 'tmp/temp'):
                    self.file(path / name)
                if n == 1:
                    self.file(path / 'valuable.txt')
                if n == 2:
                    self.file(path / 'home/.keep')
        self.age()
        with patch.object(r, 'process_paths', return_value={parent}):
            self.assertEqual(len(r.cleanup(self.root, 7, True)), 1)
        self.assertEqual(len(r.cleanup(self.root, 7, True)), 1)
        self.assertTrue((parent / 'report.json').exists())
        self.assertEqual(len(list(parent.glob('driver-*'))), 2)

    def test_release_history(self):
        base = self.root / 'local-deploy'
        keys = [f'{n:016x}-{1700000000000+n}' for n in range(12)]
        releases = [base / 'releases' / key for key in keys]
        for n, key in enumerate(keys):
            run = base / 'runs' / key
            self.file(releases[n] / 'bin')
            self.file(run / 'plan.json', json.dumps(dict(buildId=key, runtime=str(releases[n]), previousArgv=[])))
            self.file(run / 'rollback.json', json.dumps(dict(override=keys[1] if n == 2 else None)))
            if n != 6:
                self.file(run / 'activation.json', json.dumps(dict(buildId=key, passed=True)))
        self.file(releases[0] / 'node_modules/.bun/re-resizable@6/node_modules/re-resizable/lib/.keep')
        self.file(releases[4] / 'node_modules/custom/.keep')
        self.age()
        with patch.object(r, 'configured_releases', return_value={keys[2]}), \
                patch.object(r, 'process_paths', return_value={releases[3]}):
            (base / 'lock').mkdir()
            r.clean_releases(self.root, 7, True)
            (base / 'lock').rmdir()
            r.clean_releases(self.root, 7, False)
            self.assertTrue(all(path.exists() for path in releases))
            r.clean_releases(self.root, 7, True)
        self.assertEqual([i for i, path in enumerate(releases) if not path.exists()], [0, 5])
        self.assertFalse((base / 'lock').exists())

    def test_expired_scratch_and_known_legacy_fixtures(self):
        for path in ['disposable/check-123/tmp/output', 'rust-test-tmp/jait-mounts-uuid/db',
                     'source-review-build-tests/roots-ABC/first/src/lib.rs',
                     'parallel-contract-tests/run-ABC/crate/src/lib.rs']:
            self.file(path)
        self.age()
        self.assertEqual(len(r.cleanup(self.root, 7, True)), 4)

    def test_contract_cache_removed_without_source_or_reports(self):
        cache = self.cache('source-review-authoring/review/contracts-123')
        report = self.file('source-review-authoring/review/report.json')
        source = self.file('source-review-authoring/review/src/lib.rs', 'valuable edits')
        contract_report = self.file('contracts/123/report.json')
        self.age()
        self.assertEqual(r.cleanup(self.root, 7, True), [cache])
        for file in [report, source, contract_report]:
            self.assertTrue(file.exists())
        self.assertEqual(source.read_text(), 'valuable edits')

    def test_recent_nested_content_overrides_old_parent(self):
        file = self.file('disposable/quiet/tmp/new')
        self.age()
        os.utime(file, None)
        self.assertEqual(r.cleanup(self.root, 7, True), [])

    def test_keep_and_source_checkout_protected(self):
        for path in ['disposable/pinned/.keep', 'disposable/source/.git/HEAD',
                     'disposable/worktree/.git']:
            self.file(path)
        self.age()
        self.assertEqual(r.cleanup(self.root, 7, True), [])

    def test_linked_directory_markers_protect_scratch(self):
        for name in ('.keep', '.git'):
            folder = self.file('disposable/task-' + name + '/nested/out').parent
            (folder / name).symlink_to(self.root, target_is_directory=True)
        self.age()
        self.assertEqual(r.cleanup(self.root, 7, True), [])

    def test_cache_name_alone_does_not_authorize_deletion(self):
        self.file('contracts/debug/source.rs')
        self.file('source-review/123/source.ts')
        self.file('rust-test-tmp/handmade/notes.txt')
        self.file('fake/.rustc_info.json', '{}')
        self.file('fake/debug/.cargo-lock')
        self.age()
        self.assertEqual(r.cleanup(self.root, 7, True), [])

    def test_dry_run_changes_nothing(self):
        file = self.file('disposable/old/file')
        self.age()
        output = io.StringIO()
        with patch.object(r, 'process_paths', return_value=set()):
            with contextlib.redirect_stdout(output):
                self.assertEqual(r.cleanup(self.root, 7), [file.parent])
        self.assertTrue(file.exists())
        self.assertIn('would remove:', output.getvalue())
        self.assertIn('allocated', output.getvalue())
        self.assertIn('logical', output.getvalue())

    def test_size_accounting_deduplicates_hardlinks_and_sparse_files(self):
        size = 1024 * 1024
        linked = self.root / 'linked'
        separate = self.root / 'separate'
        shared = self.root / 'shared'
        for directory in (linked, separate, shared):
            directory.mkdir()
        (linked / 'one').write_bytes(random.Random(1).randbytes(size))
        os.link(linked / 'one', linked / 'two')
        os.link(linked / 'one', shared / 'alias')
        (separate / 'one').write_bytes(random.Random(2).randbytes(size))
        (separate / 'two').write_bytes(random.Random(3).randbytes(size))
        sparse_dir = self.root / 'sparse-dir'
        sparse_dir.mkdir()
        sparse = sparse_dir / 'file'
        sparse.write_bytes(b'x')
        with sparse.open('r+b') as file:
            file.truncate(8 * size)
        self.age()
        cutoff = time.time() - 7 * 86400

        ok, _, linked_entries = r.eligible(linked, cutoff, set())
        self.assertTrue(ok)
        logical, allocated = r.measurement_total(linked_entries)
        self.assertEqual(logical, size)
        ok, _, shared_entries = r.eligible(shared, cutoff, set())
        self.assertTrue(ok)
        # Per-tree accounting counts a cross-candidate hardlink once in each tree.
        self.assertEqual(r.measurement_total(shared_entries), (size, allocated))
        ok, _, separate_entries = r.eligible(separate, cutoff, set())
        self.assertTrue(ok)
        separate_logical, separate_allocated = r.measurement_total(separate_entries)
        self.assertEqual(separate_logical, size * 2)
        if separate_allocated >= size * 2:
            self.assertLess(allocated, separate_allocated)
        ok, _, sparse_entries = r.eligible(sparse_dir, cutoff, set())
        self.assertTrue(ok)
        sparse_logical, sparse_allocated = r.measurement_total(sparse_entries)
        self.assertEqual(sparse_logical, size * 8)
        if sparse_allocated != sparse_logical:
            self.assertLess(sparse_allocated, sparse_logical)

    def test_symlinks_never_traversed(self):
        file = self.file('reports/valuable')
        (self.root / 'disposable').mkdir()
        (self.root / 'disposable/linked').symlink_to(file.parent, target_is_directory=True)
        self.age()
        self.assertEqual(r.cleanup(self.root, 7, True), [])
        self.assertTrue(file.exists())

    def test_live_process_with_old_cwd_protects_scratch(self):
        file = self.file('disposable/active/output')
        self.age()
        child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'], cwd=file.parent)
        try:
            self.assertEqual(r.cleanup(self.root, 7, True), [])
        finally:
            child.terminate()
            child.wait()
        self.assertEqual(r.cleanup(self.root, 7, True), [file.parent])

    def test_target_environment_protects_idle_cargo_profile(self):
        cache = self.cache('contracts-123')
        self.age()
        child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'],
                                 env=dict(os.environ, CARGO_TARGET_DIR=str(cache.parent)))
        try:
            self.assertEqual(r.cleanup(self.root, 7, True), [])
        finally:
            child.terminate()
            child.wait()

    def test_incomplete_discovery_aborts_before_deletion(self):
        file = self.file('disposable/old/file')
        self.age()
        with patch.object(r, 'MAX_ENTRIES', 1):
            with self.assertRaises(RuntimeError):
                r.cleanup(self.root, 7, True)
        self.assertTrue(file.exists())

    def test_unwritable_build_kept_intact_while_other_build_expires(self):
        first = self.file('disposable/mixed/first')
        locked = self.file('disposable/mixed/target/.rustc_info.json')
        other = self.file('disposable/other/output')
        self.age()
        access = os.access
        with patch.object(r, 'process_paths', return_value=set()), patch.object(
                os, 'access', side_effect=lambda p, mode: p != locked.parent and access(p, mode)):
            self.assertEqual(r.cleanup(self.root, 7, True), [other.parent])
        self.assertTrue(first.exists())
        self.assertTrue(locked.exists())
        self.assertFalse(other.exists())

    def test_manager_requires_systemd_pid(self):
        uid = os.getuid()
        self.file('99/status', 'PPid: 1')
        self.file('99/comm', 'systemd')
        self.file('99/cgroup', f'0::/user.slice/user-{uid}.slice/user@{uid}.service/init.scope')
        with patch.object(subprocess, 'run') as run:
            run.return_value.stdout = b'99'
            self.assertTrue(r.is_system_service(self.root / '99'))
            run.return_value.stdout = b'98'
            self.assertFalse(r.is_system_service(self.root / '99'))
            run.side_effect = OSError()
            self.assertFalse(r.is_system_service(self.root / '99'))

    def test_document_worker_requires_known_parent_and_roots(self):
        uid = os.getuid()
        group = f'0::/user.slice/user-{uid}.slice/user@{uid}.service/app.slice/jait-gateway.service'
        self.file('99/status', 'PPid: 98')
        self.file('99/comm', 'zword-mcp')
        self.file('99/cgroup', group)
        self.file('98/cgroup', group)
        binary = self.file('.local/bin/zword-mcp')
        store = self.file('zword/store/a').parent
        samples = self.file('zword/samples/a').parent
        args = [str(binary), '--worker-process', '--store', str(store), '--import-root', str(samples)]
        cmd = self.file('99/cmdline', chr(0).join(args))
        with patch.object(Path, 'home', return_value=self.root):
            proc = self.root / '99'
            self.assertFalse(r.is_system_service(proc))
            (self.root / '98/exe').symlink_to(binary)
            self.assertTrue(r.is_system_service(proc))
            cmd.write_text(chr(0).join(args + ['/tmp/other']))
            self.assertFalse(r.is_system_service(proc))
            cmd.write_text(chr(0).join(args[:-1] + [str(self.root)]))
            self.assertFalse(r.is_system_service(proc))

    def test_uninspectable_process_aborts_before_deletion(self):
        file = self.file('disposable/old/file')
        self.age()
        with patch.object(r, 'process_paths', side_effect=RuntimeError('cannot inspect')):
            with self.assertRaises(RuntimeError):
                r.cleanup(self.root, 7, True)
        self.assertTrue(file.exists())

    def test_parent_keep_preserves_nested_cache(self):
        cache = self.cache('source-review-authoring/review/target')
        self.file('source-review-authoring/review/.keep')
        self.age()
        self.assertEqual(r.cleanup(self.root, 7, True), [])
        self.assertTrue(cache.exists())

    def test_open_file_protects_quiet_scratch(self):
        file = self.file('disposable/open/output')
        self.age()
        child = subprocess.Popen([sys.executable, '-c',
            'import os,time; f=open(os.environ["RETENTION_TEST_FILE"]); time.sleep(30)'],
            env=dict(os.environ, RETENTION_TEST_FILE=str(file)))
        try:
            self.assertEqual(r.cleanup(self.root, 7, True), [])
        finally:
            child.terminate()
            child.wait()

    def test_malformed_cargo_metadata_is_preserved(self):
        cache = self.cache('broken-cache')
        (cache.parent / '.rustc_info.json').write_text('{malformed')
        self.age()
        self.assertEqual(r.cleanup(self.root, 7, True), [])
        self.assertTrue(cache.exists())

    def test_completed_runner_releases_lock(self):
        self.assertEqual(r.run(self.root, 'completed', [sys.executable, '-c', 'pass']), 0)
        self.age()
        self.assertEqual(len(r.cleanup(self.root, 7, True)), 1)

    def test_legacy_root_lock_still_blocks_cleanup(self):
        expired = self.file('disposable/expired/output')
        self.age()
        with (self.root / '.retention.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_SH)
            with patch.object(r, 'process_paths', side_effect=AssertionError('lock should skip')):
                self.assertEqual(r.cleanup(self.root, 7, True), [])
        self.assertTrue(expired.exists())

    def test_managed_runner_locks_only_its_own_output(self):
        expired = self.file('disposable/expired/output')
        ready = self.root / 'ready.json'
        code = ('import os,json,time; from pathlib import Path; '
                'Path(os.environ["RETENTION_TEST_READY"]).write_text(json.dumps('
                '{k:os.environ[k] for k in ["CARGO_TARGET_DIR","TMPDIR","JAIT_DISPOSABLE_DIR"]})); '
                'time.sleep(30)')
        child = subprocess.Popen([sys.executable, '-B', str(ROOT / 'scripts/artifact-retention.py'),
                                  '--root', str(self.root), '--run', 'test', '--', sys.executable, '-c', code],
                                 env=dict(os.environ, RETENTION_TEST_READY=str(ready)), start_new_session=True)
        try:
            deadline = time.monotonic() + 5
            while not ready.exists() and time.monotonic() < deadline:
                time.sleep(.02)
            env = json.loads(ready.read_text())
            self.assertTrue(Path(env['CARGO_TARGET_DIR']).is_relative_to(self.root / 'disposable'))
            self.assertTrue(Path(env['TMPDIR']).is_dir())
            self.age()
            # The worker must keep its lock after the wrapper exits.
            child.terminate()
            child.wait(timeout=5)
            with patch.object(r, 'process_paths', return_value=set()):
                self.assertEqual(r.cleanup(self.root, 7, True), [expired.parent])
            self.assertFalse(expired.exists())
            self.assertTrue(Path(env['JAIT_DISPOSABLE_DIR']).is_dir())
        finally:
            import signal
            os.killpg(child.pid, signal.SIGTERM)
            child.wait()

    @unittest.skipUnless(sys.platform == 'linux', 'the compile queue uses flock')
    def test_runner_queues_gateway_compiles_unless_a_wrapper_is_set(self):
        code = 'import json,os; print(json.dumps(os.environ.get("RUSTC_WRAPPER")))'
        env = {k: v for k, v in os.environ.items() if 'RUSTC_WRAPPER' not in k}

        def wrapper(**extra):
            out = subprocess.run([sys.executable, '-B', str(ROOT / 'scripts/artifact-retention.py'),
                                  '--root', str(self.root), '--run', 'queue', '--', sys.executable, '-c', code],
                                 env=env | extra, capture_output=True, text=True, check=True)
            return json.loads(out.stdout.strip().splitlines()[-1])

        self.assertEqual(wrapper(), str(ROOT / 'packages/gateway-rust/tooling/rustc-queue.sh'))
        self.assertEqual(wrapper(RUSTC_WRAPPER='sccache'), 'sccache')

    def test_long_colon_path_and_oversized_env_do_not_abort_cleanup(self):
        expired = self.file('disposable/expired/output')
        active_bin = self.file('disposable/in-path/tool')
        self.age()
        long_path = os.pathsep.join([str(active_bin.parent)] + [f'/nonexistent/segment-{i:04d}' for i in range(250)])
        self.assertGreater(len(long_path), 4096)
        oversized_val = '/' + ('a' * 5000)
        child = subprocess.Popen(
            [sys.executable, '-c', 'import time; time.sleep(30)'],
            env=dict(os.environ, PATH=long_path, OVERSIZED_PATH=oversized_val),
        )
        try:
            self.assertEqual(r.cleanup(self.root, 7, True), [expired.parent])
            self.assertTrue(active_bin.exists())
        finally:
            child.terminate()
            child.wait()


if __name__ == '__main__':
    unittest.main()
