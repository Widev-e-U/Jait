"""Exercise the actual reporter and Cargo with one offline contract."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/python3").exists(), "Linux admission")
class TranslatedQueue(unittest.TestCase):
    def test_release_before_execution(self):
        parent = ROOT / ".jait/artifacts/disposable"
        parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=parent, prefix="translated-test-") as work:
            root = Path(work)
            crate = root / "tests/contract"
            for name in ("tests/contract/src/bin/translated-contract.rs", "tests/contract/src/evidence.rs",
                         "tests/contract/run.mjs", "packages/gateway-rust/tooling/run-evidence.mjs",
                         "packages/gateway-rust/tooling/rust-build-queue.mjs",
                         "packages/gateway-rust/tooling/rust-build-resources.mjs"):
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / name, root / name)
            for name in ("packages/gateway", "packages/shared/src", ".github/workflows", "tests/contract/tests"):
                (root / name).mkdir(parents=True)
            for name in ("package.json", "bun.lock", ".github/workflows/ci.yml", ".github/workflows/release.yml"):
                (root / name).touch()
            dependencies = [line for line in (ROOT / "tests/contract/Cargo.toml").read_text().splitlines()
                            if line.split(" ")[0] in {"sha2", "hex", "anyhow", "serde_json", "ctrlc", "uuid"}]
            (crate / "Cargo.toml").write_text('[package]\nname="probe"\nversion="0.1.0"\nedition="2024"\n[dependencies]\n'
                                              + "\n".join(dependencies) + "\n[profile.dev]\ndebug=0\n")
            (crate / "tests/tail_static.rs").write_text("""
#[test]
fn released() {
    assert!(std::env::var_os("JAIT_RUST_BUILD_QUEUE_HELD").is_none());
    assert!(std::env::var_os("JAIT_TRANSLATED_LOCK_FD").is_none());
    assert!(std::env::current_exe().unwrap().starts_with(std::env::current_dir().unwrap().join(".jait/artifacts/disposable")));
    assert!(std::process::Command::new("flock").args(["-n", ".jait/artifacts/gateway-rust/build-queue.lock", "true"])
        .status().unwrap().success());
}
""")
            env = dict(os.environ, TMPDIR=work, CARGO_NET_OFFLINE="true")
            for key in ("JAIT_RUST_BUILD_QUEUE_ROOT", "JAIT_RUST_BUILD_QUEUE_HELD", "JAIT_TRANSLATED_LOCK_FD"):
                env.pop(key, None)
            subprocess.run(["cargo", "generate-lockfile"], cwd=crate, env=env, check=True)
            subprocess.run(["node", "tests/contract/run.mjs", "translated-report"], cwd=root,
                           env=env, timeout=120, check=True)
            self.assertEqual(list((root / ".jait/artifacts/disposable").iterdir()), [])


if __name__ == "__main__":
    unittest.main()
