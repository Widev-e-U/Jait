//! Lightweight detached PTY holder binary (`jait-pty-holder`).
//!
//! Keeps one local terminal's PTY and 4 MiB output ring buffer alive across
//! `jait-gateway` restarts and redeploys.

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    use jait_gateway::surfaces::pty_holder::{HolderSpawnConfig, default_holder_dir, run_holder_server};
    use std::path::PathBuf;

    let mut args = std::env::args().skip(1);
    let mut dir = default_holder_dir();
    let mut id = String::new();
    let mut session_id = "default".to_owned();
    let mut user_id = "local".to_owned();
    let mut cwd = "/tmp".to_owned();
    let mut shell = "/bin/sh".to_owned();
    let mut cols = 120u16;
    let mut rows = 30u16;
    let mut keep = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => {
                if let Some(v) = args.next() {
                    dir = PathBuf::from(v);
                }
            }
            "--id" => {
                if let Some(v) = args.next() {
                    id = v;
                }
            }
            "--session-id" => {
                if let Some(v) = args.next() {
                    session_id = v;
                }
            }
            "--user-id" => {
                if let Some(v) = args.next() {
                    user_id = v;
                }
            }
            "--cwd" => {
                if let Some(v) = args.next() {
                    cwd = v;
                }
            }
            "--shell" => {
                if let Some(v) = args.next() {
                    shell = v;
                }
            }
            "--cols" => {
                if let Some(v) = args.next().and_then(|s| s.parse().ok()) {
                    cols = v;
                }
            }
            "--rows" => {
                if let Some(v) = args.next().and_then(|s| s.parse().ok()) {
                    rows = v;
                }
            }
            "--keep" => keep = true,
            _ => {}
        }
    }

    if id.is_empty() {
        eprintln!("jait-pty-holder: --id is required");
        return std::process::ExitCode::from(2);
    }

    let cfg = HolderSpawnConfig {
        holder_dir: dir,
        id,
        session_id,
        user_id,
        project_root: cwd,
        shell,
        cols,
        rows,
        keep,
    };
    match run_holder_server(cfg) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("jait-pty-holder: {error}");
            std::process::ExitCode::from(1)
        }
    }
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("jait-pty-holder is only supported on Unix platforms");
    std::process::ExitCode::from(1)
}
