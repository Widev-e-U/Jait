//! The desktop owns the sharing decision. The gateway can only inspect or use it.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const DISTRO: &str = "JaitWorker";
const MAX_OUTPUT: usize = 32 * 1024;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WORKER_CHECK: &str = r#"if [ "$(id -u)" -eq 0 ]; then
  echo 'Configure an unprivileged JaitWorker default user.' >&2
  exit 1
fi
if grep -Eq ' - (9p|drvfs) [[:alpha:]]:' /proc/self/mountinfo ||
   grep -qs '^enabled' /proc/sys/fs/binfmt_misc/WSLInterop; then
  echo 'Disable Windows drive mounts and Windows interop in JaitWorker.' >&2
  exit 1
fi
"#;

#[derive(Default)]
pub(super) struct ResourceWorker(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    sharing: bool,
    stop_failed: bool,
    job: Option<Job>,
}

struct Job {
    owner: String,
    id: String,
    child: Child,
    status: Option<&'static str>,
    exit_code: Option<i32>,
    output: Arc<Mutex<VecDeque<u8>>>,
    completion: Option<Box<dyn FnOnce(Value) + Send>>,
}

impl Job {
    fn refresh(&mut self) -> Result<(), String> {
        if self.status.is_none() {
            if let Some(exit) = self.child.try_wait().map_err(|e| e.to_string())? {
                self.exit_code = exit.code();
                self.status = Some(if exit.success() {
                    "succeeded"
                } else {
                    "failed"
                });
                self.report_completion();
            }
        }
        Ok(())
    }

    fn report_completion(&mut self) {
        if let Some(notify) = self.completion.take() {
            notify(self.result());
        }
    }

    fn result(&self) -> Value {
        let output: Vec<u8> = self.output.lock().iter().copied().collect();
        json!({
            "jobId": self.id, "status": self.status.unwrap_or("running"),
            "exitCode": self.exit_code, "outputTail": String::from_utf8_lossy(&output),
        })
    }
}

fn wsl() -> Result<Command, String> {
    let root = std::env::var_os("SystemRoot").ok_or("Windows system directory is unavailable")?;
    let mut command = Command::new(PathBuf::from(root).join("System32").join("wsl.exe"));
    command.creation_flags(CREATE_NO_WINDOW);
    Ok(command)
}

fn collect(mut stream: impl Read + Send + 'static, output: Arc<Mutex<VecDeque<u8>>>) {
    std::thread::spawn(move || {
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = stream.read(&mut buf) {
            let mut output = output.lock();
            let discard = (output.len() + n).saturating_sub(MAX_OUTPUT);
            output.drain(..discard);
            output.extend(&buf[..n]);
        }
    });
}

impl ResourceWorker {
    pub(super) fn share(&self) -> Result<(), String> {
        let mut state = self.0.lock();
        if state.stop_failed {
            return Err("Stop sharing again to finish stopping the previous worker.".into());
        }
        let list = wsl()?
            .args(["--list", "--verbose"])
            .output()
            .map_err(|e| e.to_string())?;
        let listing = if list.stdout.contains(&0) {
            String::from_utf16_lossy(
                &list
                    .stdout
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect::<Vec<_>>(),
            )
        } else {
            String::from_utf8_lossy(&list.stdout).into_owned()
        };
        let installed = listing.lines().any(|line| {
            let mut fields = line
                .trim_start_matches('\u{feff}')
                .trim()
                .trim_start_matches('*')
                .split_whitespace();
            fields.next() == Some(DISTRO) && fields.last() == Some("2")
        });
        if !list.status.success() || !installed {
            return Err(format!(
                "Set up the dedicated {DISTRO} WSL 2 distribution before sharing this PC.\n\n\
                 In PowerShell, run: wsl --install Ubuntu --name {DISTRO}\n\n\
                 Finish the Linux user setup and configure the worker as described in the Jait setup guide."
            ));
        }
        state.sharing = true;
        Ok(())
    }

    pub(super) fn stop(&self) -> Result<(), String> {
        let mut state = self.0.lock();
        let should_terminate = state.sharing || state.stop_failed;
        state.sharing = false;
        if !should_terminate {
            return Ok(());
        }
        // Hold the lock through termination so a new share or job cannot race
        // the dead switch. Terminate the distro to include detached descendants.
        state.stop_failed = true;
        if let Some(job) = state.job.as_mut() {
            let _ = job.refresh();
            if job.status.is_none() && job.child.kill().is_ok() {
                // Close the launcher first so it cannot start WSL after termination.
                let _ = job.child.wait();
            }
        }
        let mut stop = wsl()?
            .args(["--terminate", DISTRO])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match stop.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                _ => {
                    if stop.kill().is_ok() {
                        let _ = stop.wait();
                    }
                    return Err(format!("Could not stop {DISTRO}. Try Stop sharing again."));
                }
            }
        }
        state.stop_failed = false;
        if let Some(job) = state.job.as_mut() {
            if job.status.is_none() {
                job.status = Some("interrupted");
                job.report_completion();
            }
        }
        Ok(())
    }

    pub(super) fn dispatch(
        &self,
        args: &Value,
        owner: Option<&str>,
        completion: impl FnOnce(Value) + Send + 'static,
    ) -> Result<Value, String> {
        let mut state = self.0.lock();
        match args.get("action").and_then(Value::as_str) {
            Some("status") => {
                let message = if state.stop_failed {
                    "This PC is unavailable. The previous worker could not be stopped."
                } else if state.sharing {
                    "This PC is sharing its resources with Jait."
                } else {
                    "The owner is using this PC. Resource sharing is off."
                };
                Ok(json!({"ok": true, "message": message, "data": {"sharing": state.sharing}}))
            }
            Some("result") => {
                let job = state
                    .job
                    .as_mut()
                    .filter(|job| {
                        Some(job.owner.as_str()) == owner
                            && args.get("jobId").and_then(Value::as_str) == Some(job.id.as_str())
                    })
                    .ok_or("No matching job for this chat.")?;
                job.refresh()?;
                Ok(json!({"ok": true, "message": "Worker job status.", "data": job.result()}))
            }
            Some("start") => {
                if !state.sharing {
                    return Err("The owner is using this PC. Resource sharing is off.".into());
                }
                if let Some(job) = state.job.as_mut() {
                    job.refresh()?;
                    if job.status.is_none() {
                        return Err("The PC already has a running resource job.".into());
                    }
                }
                let owner = owner
                    .filter(|s| !s.is_empty())
                    .ok_or("A chat is required to start a resource job.")?;
                let id = args
                    .get("jobId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or("Missing job ID.")?;
                let script = args
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty() && s.len() <= 16_384)
                    .ok_or("Supply a Linux shell command of up to 16 KiB.")?;
                let mut child = wsl()?
                    .args([
                        "--distribution",
                        DISTRO,
                        "--cd",
                        "~",
                        "--exec",
                        "/bin/bash",
                        "--noprofile",
                        "--norc",
                        "-s",
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| e.to_string())?;
                let output = Arc::new(Mutex::new(VecDeque::new()));
                collect(child.stdout.take().expect("piped stdout"), output.clone());
                collect(child.stderr.take().expect("piped stderr"), output.clone());
                let mut stdin = child.stdin.take().expect("piped stdin");
                let script = script.to_owned();
                std::thread::spawn(move || {
                    if stdin.write_all(WORKER_CHECK.as_bytes()).is_err() {
                        return;
                    }
                    let _ = writeln!(stdin, "{script}");
                });
                state.job = Some(Job {
                    owner: owner.into(),
                    id: id.into(),
                    child,
                    status: None,
                    exit_code: None,
                    output,
                    completion: Some(Box::new(completion)),
                });
                let worker = self.0.clone();
                let job_id = id.to_owned();
                std::thread::spawn(move || loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let mut state = worker.lock();
                    let Some(job) = state.job.as_mut().filter(|job| job.id == job_id) else {
                        break;
                    };
                    if job.refresh().is_err() || job.status.is_some() {
                        break;
                    }
                });
                Ok(
                    json!({"ok": true, "message": "Started the job in JaitWorker.", "data": {"jobId": id, "status": "running"}}),
                )
            }
            _ => Err("Unsupported resource worker action.".into()),
        }
    }
}
