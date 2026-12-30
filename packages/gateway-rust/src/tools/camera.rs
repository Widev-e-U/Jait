//! The gateway owns operation choice, user/session scope and the worker lifetime.
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command, sync::oneshot};

pub static DEFINITIONS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../gateway/bin/camera.json"))
        .expect("camera definitions")
});

type Key = (String, String);
static ACTIVE: LazyLock<Mutex<HashMap<Key, oneshot::Sender<()>>>> = LazyLock::new(Default::default);

struct Capture(Key);
impl Drop for Capture {
    fn drop(&mut self) {
        ACTIVE.lock().unwrap().remove(&self.0);
    }
}

pub async fn execute(name: &str, user: String, session: String, input: Value) -> Value {
    if user.is_empty() || session.is_empty() {
        return json!({"ok":false,"message":"Camera tools need an active signed-in chat."});
    }
    let key = (user, session);
    let operation = name.trim_start_matches("camera.");
    if operation == "stop" {
        let mut active = ACTIVE.lock().unwrap();
        let message = if let Some(sender) = active.get_mut(&key) {
            let _ = std::mem::replace(sender, oneshot::channel().0).send(());
            "Camera cancellation requested."
        } else {
            "No active camera."
        };
        return json!({"ok":true,"message":message});
    }
    let body = input.to_string();
    if body.len() > 4096 {
        return json!({"ok":false,"message":"Camera arguments too long."});
    }
    let (tx, rx) = oneshot::channel();
    let capture = matches!(operation, "snapshot" | "live");
    let _guard = if capture {
        let mut active = ACTIVE.lock().unwrap();
        if active.contains_key(&key) {
            return json!({"ok":false,"message":"Stop the current camera first."});
        }
        active.insert(key.clone(), tx);
        Some(Capture(key))
    } else {
        None
    };
    let deadline = Duration::from_secs(if operation == "install" { 120 } else { 60 });
    tokio::select! {
        biased;
        _=rx, if capture=>json!({"ok":false,"message":"Camera stopped."}),
        result=tokio::time::timeout(deadline,worker(operation,body))=>result.ok().flatten().unwrap_or_else(||json!({"ok":false,"message":"Camera worker failed or timed out. Check Python 3 and local dependencies."})),
    }
}

async fn worker(operation: &str, body: String) -> Option<Value> {
    let mut child = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            include_str!("../../../gateway/bin/camera.py"),
            operation,
        ])
        .current_dir(std::env::var_os("HOME")?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(body.as_bytes()).await.ok()?;
    let output = child.wait_with_output().await.ok()?;
    if !output.status.success() || output.stdout.len() > 262144 {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}
