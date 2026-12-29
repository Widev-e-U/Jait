use super::super::{Connection, write_private};
use super::*;
use std::path::PathBuf;
use std::process::Command;

struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("saved-node-{}", uuid::Uuid::new_v4()));
        // Let prepare create its private directory even with a group-write umask.
        prepare(&path).unwrap();
        Self(path)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn reference(path: &Path, write: bool) -> serde_json::Value {
    let output = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../gateway"))
        .args(["--input-type=module", "-e", r#"
          import { readPrivateTerminalState as read, writePrivateTerminalState as write } from "./bin/terminal-state.mjs";
          const file = process.argv[1];
          if (process.argv[2] === "write") {
            await write(file, { gateway: "https://device.invalid/", nodeName: "laptop Δ" });
          }
          console.log(JSON.stringify((await read(file)) ?? null));
        "#])
        .arg(path)
        .arg(if write {"write"} else {"read"})
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn saved_settings_round_trip_between_node_and_rust_without_truncating_the_old_file() {
    let dir = Sandbox::new();
    let path = dir.0.join("node-connection.json");
    assert!(connection(&path).unwrap().is_none());
    assert!(reference(&path, false).is_null());
    let saved = reference(&path, true);
    let mut entry = connection(&path).unwrap().unwrap();
    assert_eq!(serde_json::to_value(&entry).unwrap(), saved);
    let old = fs::File::open(&path).unwrap();
    entry.node_name = None;
    write_private(&path, &encode(&entry).unwrap()).unwrap();
    assert_eq!(
        reference(&path, false),
        serde_json::json!({"gateway":"https://device.invalid/"})
    );
    assert_eq!(
        serde_json::from_reader::<_, serde_json::Value>(old).unwrap(),
        saved
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let info = fs::metadata(&path).unwrap();
        assert_eq!(info.mode() & 0o777, 0o600);
        // SAFETY: geteuid has no preconditions or failure case.
        assert_eq!(info.uid(), unsafe { libc::geteuid() });
    }
}

#[test]
fn saved_settings_use_the_reference_byte_boundary_and_reject_invalid_json_privately() {
    let dir = Sandbox::new();
    let path = dir.0.join("node-connection.json");
    let mut entry = Connection {
        gateway: "https://device.invalid/".into(),
        node_name: Some("Δ".into()),
    };
    let remaining = LIMIT as usize - encode(&entry).unwrap().len();
    entry
        .node_name
        .as_mut()
        .unwrap()
        .push_str(&"x".repeat(remaining));
    let full = encode(&entry).unwrap();
    assert_eq!(full.len(), LIMIT as usize);
    write_private(&path, &full).unwrap();
    assert_eq!(
        serde_json::to_value(connection(&path).unwrap().unwrap()).unwrap(),
        reference(&path, false)
    );
    entry.node_name.as_mut().unwrap().push('x');
    assert!(encode(&entry).is_err());
    assert_eq!(read(&path).unwrap().unwrap(), full);
    write_private(&path, &format!("{full} ")).unwrap();
    assert!(reference(&path, false).is_null());
    assert!(connection(&path).is_err());
    write_private(&path, r#"{"gateway":"private-canary""#).unwrap();
    assert!(reference(&path, false).is_null());
    let message = connection(&path).err().unwrap().to_string();
    assert!(message.contains("invalid") && !message.contains("private-canary"));
}

#[test]
fn failed_state_rename_removes_only_the_new_temporary_file() {
    let dir = Sandbox::new();
    let dest = dir.0.join("reserved");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("prior"), "intact").unwrap();
    let entries = || {
        fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = entries();
    assert!(write_private(&dest, "unused").is_err());
    assert_eq!(fs::read_to_string(dest.join("prior")).unwrap(), "intact");
    assert_eq!(entries(), before);
}

#[cfg(unix)]
#[test]
fn private_state_rejects_directory_aliases_and_readable_or_shared_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = Sandbox::new();
    let path = dir.0.join("node-connection.json");
    let link = dir.0.join("alias");
    let private = reference(&path, true);
    symlink(&path, &link).unwrap();
    assert!(reference(&link, false).is_null());
    assert!(read(&link).is_err());
    assert_eq!(reference(&path, false), private);
    fs::remove_file(&link).unwrap();
    fs::hard_link(&path, &link).unwrap();
    assert!(read(&path).is_err());
    fs::remove_file(&link).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(reference(&path, false).is_null());
    assert!(read(&path).is_err());
    assert!(read(&dir.0).is_err());
    symlink(&dir.0, &link).unwrap();
    assert!(prepare(&link.join("unexpected")).is_err());
    assert!(!dir.0.join("unexpected").exists());
    fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o770)).unwrap();
    assert!(prepare(&dir.0).is_err());
}
