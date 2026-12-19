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
const WORKER_USER: &str = "worker";
const SETUP_SCRIPT: &str = r#"set -e
if ! id -u worker >/dev/null 2>&1; then
  useradd -m -s /bin/bash worker
fi
cat > /etc/wsl.conf <<'EOF'
[automount]
enabled=false
[interop]
enabled=false
appendWindowsPath=false
[user]
default=worker
EOF
"#;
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

#[derive(Clone, Default)]
pub(super) struct ResourceWorker(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    sharing: bool,
    setting_up: bool,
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

/// wsl.exe emits UTF-16LE when its output is captured on some builds.
fn decode_output(bytes: &[u8]) -> String {
    if bytes.contains(&0) {
        String::from_utf16_lossy(
            &bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn listing_has_worker(listing: &str) -> bool {
    listing.lines().any(|line| {
        let mut fields = line
            .trim_start_matches('\u{feff}')
            .trim()
            .trim_start_matches('*')
            .split_whitespace();
        fields.next() == Some(DISTRO) && fields.last() == Some("2")
    })
}

fn listing_running(listing: &str) -> bool {
    listing.lines().any(|line| {
        let mut fields = line
            .trim_start_matches('\u{feff}')
            .trim()
            .trim_start_matches('*')
            .split_whitespace();
        fields.next() == Some(DISTRO) && fields.next() == Some("Running")
    })
}

fn wsl_list() -> Result<String, String> {
    let list = wsl()?
        .args(["--list", "--verbose"])
        .output()
        .map_err(|e| e.to_string())?;
    if !list.status.success() {
        let tail = decode_output(&list.stderr);
        let tail = tail.trim();
        return Err(if tail.is_empty() {
            "WSL is unavailable. Run `wsl --status` in PowerShell to check your WSL 2 installation."
                .into()
        } else {
            format!("WSL is unavailable:\n\n{tail}")
        });
    }
    Ok(decode_output(&list.stdout))
}

fn distro_installed() -> Result<bool, String> {
    Ok(listing_has_worker(&wsl_list()?))
}

fn distro_running() -> bool {
    wsl_list()
        .map(|listing| listing_running(&listing))
        .unwrap_or(false)
}

/// Terminate the distro and wait until WSL reports it stopped. `--terminate`
/// returns before the VM has finished tearing down, and a launch issued in
/// that window can join the still-running VM — which started before
/// `/etc/wsl.conf` was written, so it keeps Windows mounts/interop enabled
/// and may run under the pre-configuration default user.
fn terminate_and_wait() {
    if let Ok(mut command) = wsl() {
        let _ = command
            .args(["--terminate", DISTRO])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while distro_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn tail_text(text: &str) -> String {
    tail_chars(text, 500)
}

fn tail_chars(text: &str, max: usize) -> String {
    let text = text.trim();
    let start = text.len().saturating_sub(max);
    let start = (start..text.len())
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(text.len());
    text[start..].to_string()
}

/// Provisions the unprivileged default user and writes `/etc/wsl.conf`
/// disabling Windows drive mounts/interop. Idempotent: safe to re-run on an
/// already-configured distro (the user exists, the file is rewritten).
fn configure_worker() -> Result<(), String> {
    let configure = wsl()?
        .args([
            "--distribution",
            DISTRO,
            "--user",
            "root",
            "--exec",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            SETUP_SCRIPT,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !configure.status.success() {
        return Err(format!(
            "Jait installed {DISTRO} but could not configure its worker user.\n\n{}\n\n\
             Click Share with Jait again to retry setup.",
            tail_text(&decode_output(&configure.stderr))
        ));
    }
    Ok(())
}

/// Runs the worker checks as the distro's default user. On failure the error
/// carries the evidence the check saw (effective user, `/etc/wsl.conf`, the
/// mount lines that matched, `/mnt` contents, interop state) instead of only
/// the generic remediation line, so a failed setup is diagnosable from the
/// dialog alone.
fn verify_worker() -> Result<(), String> {
    let verify_script = format!(
        "check_rc=0\n({WORKER_CHECK}) || check_rc=$?\n\
         if [ \"$check_rc\" -ne 0 ]; then\n\
         {{\n\
         echo \"check failed (rc=$check_rc), user: $(id -un) uid: $(id -u)\";\n\
         echo '--- /etc/wsl.conf ---'; cat /etc/wsl.conf 2>/dev/null;\n\
         echo '--- matching mounts ---'; grep -E ' - (9p|drvfs) [[:alpha:]]:' /proc/self/mountinfo;\n\
         echo '--- /mnt ---'; ls /mnt 2>/dev/null;\n\
         echo '--- interop ---'; cat /proc/sys/fs/binfmt_misc/WSLInterop 2>/dev/null;\n\
         }} >&2;\n\
         exit \"$check_rc\";\n\
         fi\n\
         id -un"
    );
    let verify = wsl()?
        .args([
            "--distribution",
            DISTRO,
            "--exec",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            &verify_script,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let user = decode_output(&verify.stdout);
    if !verify.status.success() || user.trim() != WORKER_USER {
        return Err(format!(
            "Jait installed {DISTRO} but verification failed (default user: '{}').\n\n{}\n\n\
             Click Share with Jait again to retry setup.",
            user.trim(),
            tail_chars(&decode_output(&verify.stderr), 1800)
        ));
    }
    Ok(())
}

/// Runs on a background thread while `setting_up` is set: installs Ubuntu as
/// the dedicated distro when missing, verifies an existing distro as-is,
/// otherwise provisions the unprivileged default user, disables Windows
/// drive mounts/interop, restarts the distro cold, and re-verifies.
///
/// Configure runs twice with a waited cold restart in between: the first
/// launch lets Ubuntu finish first-boot initialization (which runs during
/// that session and can rewrite `/etc/wsl.conf`), and `terminate_and_wait`
/// ensures each following launch reads the written config from a fresh VM
/// instead of joining the pre-configuration one.
fn setup_worker() -> Result<(), String> {
    if !distro_installed().unwrap_or(false) {
        let install = wsl()?
            .args(["--install", "Ubuntu", "--name", DISTRO, "--no-launch"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if !install.status.success() || !distro_installed().unwrap_or(false) {
            let mut tail = tail_text(&decode_output(&install.stderr));
            if tail.is_empty() {
                tail = tail_text(&decode_output(&install.stdout));
            }
            return Err(format!(
                "Jait could not install the {DISTRO} Linux environment.\n\n{tail}\n\n\
                 Make sure WSL 2 works by running `wsl --status` in PowerShell, \
                 then click Share with Jait again."
            ));
        }
    }
    if verify_worker().is_ok() {
        return Ok(());
    }
    configure_worker()?;
    terminate_and_wait();
    configure_worker()?;
    terminate_and_wait();
    verify_worker()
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
    /// Entry point for the tray's Share click. Always defers to the
    /// background thread (`Ok(true)`, see [`Self::finish_setup`]): an existing
    /// distro is verified first and only reconfigured when verification
    /// fails, so a half-configured distro left behind by a failed first
    /// setup is repaired by clicking Share again instead of being trusted
    /// blindly. The preliminary `distro_installed` call only surfaces a
    /// broken WSL installation immediately, on the tray thread.
    pub(super) fn share(&self) -> Result<bool, String> {
        {
            let state = self.0.lock();
            if state.stop_failed {
                return Err("Stop sharing again to finish stopping the previous worker.".into());
            }
            if state.sharing {
                return Ok(false);
            }
            if state.setting_up {
                return Err("JaitWorker setup is already running.".into());
            }
        }
        let _ = distro_installed()?;
        self.0.lock().setting_up = true;
        Ok(true)
    }

    /// Background half of setup, spawned by the tray. Never holds the state
    /// lock while WSL installs, so status stays readable throughout.
    pub(super) fn finish_setup(&self) -> Result<(), String> {
        let result = setup_worker();
        let mut state = self.0.lock();
        state.setting_up = false;
        if result.is_ok() {
            state.sharing = true;
        }
        result
    }

    pub(super) fn stop_failed(&self) -> bool {
        self.0.lock().stop_failed
    }

    pub(super) fn stop(&self) -> Result<(), String> {
        let mut state = self.0.lock();
        if state.setting_up {
            return Err(
                "JaitWorker setup is still running. Wait for it to finish, then stop sharing."
                    .into(),
            );
        }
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
                } else if state.setting_up {
                    "Setting up the JaitWorker Linux environment. Sharing turns on when setup finishes."
                } else if state.sharing {
                    "This PC is sharing its resources with Jait."
                } else {
                    "The owner is using this PC. Resource sharing is off."
                };
                Ok(
                    json!({"ok": true, "message": message, "data": {"sharing": state.sharing, "settingUp": state.setting_up}}),
                )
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

#[cfg(test)]
mod tests {
    use super::{decode_output, listing_has_worker, listing_running, tail_chars, tail_text};

    #[test]
    fn listing_detects_worker_v2_only() {
        assert!(listing_has_worker("  JaitWorker    Stopped    2\n"));
        assert!(listing_has_worker("* JaitWorker    Running    2\n"));
        assert!(!listing_has_worker("  JaitWorker    Stopped    1\n"));
        assert!(!listing_has_worker("  Ubuntu    Running    2\n"));
        assert!(!listing_has_worker(""));
    }

    #[test]
    fn decode_handles_utf16_and_utf8() {
        let utf16: Vec<u8> = "JaitWorker 2"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode_output(&utf16), "JaitWorker 2");
        assert_eq!(decode_output(b"JaitWorker 2"), "JaitWorker 2");
    }

    #[test]
    fn listing_detects_running_worker() {
        assert!(listing_running("  JaitWorker    Running    2\n"));
        assert!(listing_running("* JaitWorker    Running    2\n"));
        assert!(!listing_running("  JaitWorker    Stopped    2\n"));
        assert!(!listing_running("  Ubuntu    Running    2\n"));
        assert!(!listing_running(""));
    }

    #[test]
    fn tail_keeps_end_on_char_boundary() {
        let text = "é".repeat(400);
        let tail = tail_text(&text);
        assert!(tail.chars().count() <= 251);
        assert!(text.ends_with(&tail));
    }

    #[test]
    fn tail_chars_respects_limit() {
        let text = "é".repeat(400);
        let tail = tail_chars(&text, 100);
        assert!(tail.chars().count() <= 51);
        assert!(text.ends_with(&tail));
        assert_eq!(tail_chars("short", 100), "short");
    }
}
