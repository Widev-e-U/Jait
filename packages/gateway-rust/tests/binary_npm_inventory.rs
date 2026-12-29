#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("npm-inventory-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn write(&self, name: &str, value: Value) {
        fs::write(self.0.join(name), serde_json::to_vec(&value).unwrap()).unwrap();
    }

    fn invoke(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .arg("--offline-npm-inventory")
            .arg(&self.0)
            .env_clear()
            .output()
            .unwrap()
    }

    fn report(&self) -> Value {
        let output = self.invoke();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn offline_npm_inventory_prefers_and_scopes_the_npm_lock() {
    let fixture = Fixture::new();
    fixture.write(
        "package.json",
        json!({
            "name": "inventory-fixture",
            "dependencies": {"fixture-dependency": "^1.0.0", "local": "file:../another"},
        }),
    );
    let package_lock = json!({
        "lockfileVersion": 3,
        "packages": {"node_modules/fixture-dependency": {"version": "1.2.3"}},
    });
    let package_row = json!({
        "ecosystem": "npm", "manifest": "package.json", "lockfile": "package-lock.json",
        "name": "fixture-dependency", "kind": "prod", "req": "^1.0.0",
        "locked": "1.2.3", "exact": false,
    });
    let no_lock = fixture.report();
    assert_eq!(no_lock["lockfiles"], json!([]));
    assert_eq!(no_lock["direct"].as_array().unwrap().len(), 1);
    assert_eq!(no_lock["direct"][0]["locked"], Value::Null);
    fixture.write("package-lock.json", package_lock.clone());
    assert_eq!(
        fixture.report(),
        json!({"lockfiles": ["package-lock.json"], "direct": [package_row]}),
    );

    let shrinkwrap = fixture.0.join("npm-shrinkwrap.json");
    fs::remove_file(fixture.0.join("package-lock.json")).unwrap();
    fixture.write("npm-shrinkwrap.json", package_lock.clone());
    let report = fixture.report();
    assert_eq!(report["lockfiles"], json!(["npm-shrinkwrap.json"]));
    assert_eq!(report["direct"][0]["locked"], "1.2.3");
    fixture.write("package-lock.json", package_lock);
    fixture.write(
        "npm-shrinkwrap.json",
        json!({"lockfileVersion": 1, "dependencies": {"fixture-dependency": {"version": "1.4.0"}}}),
    );
    let report = fixture.report();
    assert_eq!(report["lockfiles"], json!(["npm-shrinkwrap.json"]));
    assert_eq!(report["direct"][0]["locked"], "1.4.0");

    fs::remove_file(&shrinkwrap).unwrap();
    symlink("package-lock.json", &shrinkwrap).unwrap();
    let linked = fixture.invoke();
    assert!(!linked.status.success());
    assert!(linked.stdout.is_empty());
    assert!(String::from_utf8_lossy(&linked.stderr).contains("npm-shrinkwrap.json"));

    fs::remove_file(&shrinkwrap).unwrap();
    fs::write(&shrinkwrap, b"{").unwrap();
    let malformed = fixture.invoke();
    assert!(!malformed.status.success());
    assert!(malformed.stdout.is_empty());
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("npm-shrinkwrap.json"));

    fs::write(&shrinkwrap, vec![b' '; 4 * 1024 * 1024 + 1]).unwrap();
    let oversized = fixture.invoke();
    assert!(!oversized.status.success());
    assert!(oversized.stdout.is_empty());
    assert!(String::from_utf8_lossy(&oversized.stderr).contains("input exceeds 4 MiB"));
}
