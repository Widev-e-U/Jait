#[path = "../src/internal_driver.rs"]
mod internal_driver;

use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/internal-driver-transport")
            .join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }

    fn source(&self, name: &str) -> PathBuf {
        let root = self.0.join(name);
        fs::create_dir_all(root.join("tests/contract/drivers")).unwrap();
        fs::write(root.join(".env"), "JAIT_DRIVER_DOTENV=must-not-load\n").unwrap();
        let padding = (0..16_384)
            .map(|number| number.to_string())
            .collect::<Vec<_>>()
            .join(",");
        fs::write(
            root.join("tests/contract/drivers/reference.ts"),
            format!(
                r#"
const padding: number[] = [{padding}];
const revision: string = "one";
let count = 0;
export function observe() {{
  return {{ revision, padding: padding.length, count: ++count, source: import.meta.url }};
}}
"#
            ),
        )
        .unwrap();
        fs::write(
            root.join("tests/contract/drivers/internals.ts"),
            r#"
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { observe } from './reference.ts';
const request = await Bun.stdin.json();
const state = process.env.JAIT_STATE_DIR!;
mkdirSync(state, { recursive: true });
const previous = existsSync(join(state, 'seen'));
writeFileSync(join(state, 'seen'), 'seen');
process.stdout.write(JSON.stringify({
  version: 1,
  results: request.calls.map(() => ({
    ...observe(),
    pid: process.pid, home: process.env.HOME, temporary: process.env.TMPDIR,
    state, previous, cache: process.env.BUN_RUNTIME_TRANSPILER_CACHE_PATH,
    loadedDotenv: process.env.JAIT_DRIVER_DOTENV !== undefined,
  })),
}));
"#,
        )
        .unwrap();
        root
    }

    fn call(&self, root: &std::path::Path) -> Value {
        internal_driver::call(
            root,
            &self.0.join("calls"),
            json!({"version":1,"calls":[{}]}),
            &|| false,
        )
        .unwrap()[0]
            .clone()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn shared_transpilation_keeps_process_home_temp_and_state_isolated_and_source_edits_visible() {
    let fixture = Fixture::new();
    let root = fixture.source("first");
    let first = fixture.call(&root);
    let second = fixture.call(&root);
    assert_eq!(first["cache"], second["cache"]);
    assert_eq!(
        first["cache"],
        json!(root.join(".jait/artifacts/contract-bun-cache"))
    );
    for key in ["pid", "home", "temporary", "state"] {
        assert_ne!(first[key], second[key], "{key} must remain per process");
    }
    for result in [&first, &second] {
        assert_eq!(result["loadedDotenv"], false);
        assert_eq!(result["previous"], false);
        assert_eq!(result["count"], 1);
        assert_eq!(result["revision"], "one");
    }
    let cache = PathBuf::from(first["cache"].as_str().unwrap());
    assert!(fs::read_dir(&cache).unwrap().next().is_some());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    let driver = root.join("tests/contract/drivers/reference.ts");
    let modified = fs::metadata(&driver).unwrap().modified().unwrap();
    let source = fs::read_to_string(&driver).unwrap();
    fs::write(&driver, source.replace("\"one\"", "\"two\"")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&driver)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(fixture.call(&root)["revision"], "two");

    let other_root = fixture.source("second");
    let other = fixture.call(&other_root);
    assert_ne!(first["cache"], other["cache"]);
    assert_ne!(first["source"], other["source"]);
    assert_eq!(other["revision"], "one");
    assert_eq!(other["previous"], false);
}

#[test]
fn concurrent_reference_processes_reuse_compiled_code_without_sharing_state() {
    let fixture = Fixture::new();
    let root = fixture.source("concurrent");
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(|| fixture.call(&root));
        let second = scope.spawn(|| fixture.call(&root));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(first["cache"], second["cache"]);
    assert_ne!(first["home"], second["home"]);
    assert_ne!(first["pid"], second["pid"]);
    for result in [first, second] {
        assert_eq!(result["previous"], false);
        assert_eq!(result["count"], 1);
        assert_eq!(result["revision"], "one");
    }
}

#[cfg(unix)]
#[test]
fn cache_paths_reject_existing_symlinks_before_launch_or_writing_through_them() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    for (index, relative) in [
        ".jait",
        ".jait/artifacts",
        ".jait/artifacts/contract-bun-cache",
    ]
    .iter()
    .enumerate()
    {
        let root = fixture.source(&format!("symlink-{index}"));
        let outside = fixture.0.join(format!("outside-{index}"));
        fs::create_dir_all(&outside).unwrap();
        let link = root.join(relative);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&outside, &link).unwrap();
        let error = internal_driver::call(
            &root,
            &fixture.0.join("calls"),
            json!({"version":1,"calls":[{}]}),
            &|| false,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("physical directory"),
            "{error:#}"
        );
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
    }
}
