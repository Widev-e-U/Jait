//! Shared setup for tests that exercise an isolated gateway through its real binary.
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader},
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

pub(super) fn binary() -> &'static str {
    // The contract runner builds the same server with a separate test slot.
    option_env!("CARGO_BIN_EXE_gateway-native")
        .or(option_env!("CARGO_BIN_EXE_jait-gateway"))
        .expect("gateway executable")
}

pub(super) fn directory(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("binary-{name}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    directory.canonicalize().unwrap()
}

pub(super) fn launch(
    directory: &Path,
    secret: &str,
    configure: impl FnOnce(&mut Command),
) -> (Child, String) {
    launch_binary(binary(), directory, secret, configure)
}

pub(super) fn launch_binary(
    program: impl AsRef<std::ffi::OsStr>,
    directory: &Path,
    secret: &str,
    configure: impl FnOnce(&mut Command),
) -> (Child, String) {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("HOME", directory)
        .env("JAIT_RUST_APPLICATION", "1")
        .env("JAIT_RUST_PORT", "0")
        .env("JAIT_RUST_PROJECT_ROOT", directory)
        .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
        .env("JWT_SECRET", secret)
        .env("JAIT_DISABLE_PROVIDER_UPDATE_CHECKS", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    configure(&mut command);
    let mut child = command.spawn().expect("start test gateway");
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in (&mut stdout).lines().map_while(Result::ok) {
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value["event"] == "gateway.ready"
            {
                let address = value["address"]
                    .as_str()
                    .and_then(|s| s.parse::<SocketAddrV4>().ok());
                let _ = tx.send(address);
                break;
            }
        }
        drop(tx);
        // Keep the pipe open for shutdown messages without parsing the rest of the log.
        let _ = io::copy(&mut stdout, &mut io::sink());
    });
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Some(address)) if *address.ip() == Ipv4Addr::LOCALHOST && address.port() != 0 => {
            (child, format!("http://{address}"))
        }
        failure => {
            let _ = child.kill();
            let status = child.wait();
            panic!("test gateway failed to start: {failure:?}, exit: {status:?}");
        }
    }
}
