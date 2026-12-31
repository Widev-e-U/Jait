//! Production host adapter for the command sandbox manager.
//!
//! The host binds every request to one canonical authorized project root. It
//! never interprets shell syntax itself; the manager supplies a fixed argv.
use crate::{
    contracts::bounded_json::Utf16Text,
    security::{
        agent_sandbox_owner::{
            SystemHost, command_sandbox_gateway, command_sandbox_owner, command_sandbox_owner_alive,
        },
        sandbox_background_process::RunnerResult,
        sandbox_manager::{ContainerRuntime, Host},
        worktree_sandbox::worktree_git_mount_args,
    },
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use std::{
    io,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::io::AsyncReadExt;

const MAX_RUNNER_OUTPUT_BYTES: usize = 200_000;
const HOME_UID_MODE: u32 = 0o700;
const COMMAND_SANDBOX_HEALTH_TIMEOUT_MS: u64 = 3_000;
/// TS `containerBinary()` probes `--version` with a 5s timeout
/// (`sandbox-manager.ts:42`), separate from the 3s health check above.
const RUNTIME_PROBE_TIMEOUT_MS: u64 = 5_000;

fn runtime_binary(runtime: ContainerRuntime) -> &'static str {
    match runtime {
        ContainerRuntime::Docker => "docker",
        ContainerRuntime::Podman => "podman",
    }
}

/// Probe for `docker` first and fall back to `podman`, matching `sandbox-manager.ts`.
pub async fn detect_container_runtime() -> Option<ContainerRuntime> {
    for runtime in [ContainerRuntime::Docker, ContainerRuntime::Podman] {
        let probe = run_bounded(
            vec![runtime_binary(runtime).into(), "--version".into()],
            RUNTIME_PROBE_TIMEOUT_MS,
        )
        .await;
        if let Ok(result) = probe
            && !result.timed_out
            && result.exit_code == Some(0.0)
        {
            return Some(runtime);
        }
    }
    None
}

async fn assert_command_sandbox_available_with<F, Fut>(
    runtime: ContainerRuntime,
    runner: F,
) -> Result<(), HostError>
where
    F: FnOnce(Vec<String>, u64) -> Fut,
    Fut: std::future::Future<Output = Result<RunnerResult, HostError>>,
{
    let health = runner(
        vec![
            runtime_binary(runtime).into(),
            "info".into(),
            "--format".into(),
            "{{.ServerVersion}}".into(),
        ],
        COMMAND_SANDBOX_HEALTH_TIMEOUT_MS,
    )
    .await?;
    if health.timed_out || health.exit_code != Some(0.0) {
        let reason = if health.timed_out {
            "timed out".to_string()
        } else {
            // TS `runDockerProcess` trims output with JS `.trim()` and
            // substitutes "(no output)" when nothing remains.
            let output = String::from_utf16_lossy(&health.output.0);
            let trimmed = crate::text::js_trim(&output);
            if trimmed.is_empty() {
                "(no output)".to_string()
            } else {
                trimmed.to_string()
            }
        };
        return Err(invalid(format!(
            "Command sandbox unavailable: container runtime health check failed ({reason}). Start Docker/Podman or disable default Docker sandboxing in Settings → General."
        )));
    }
    Ok(())
}

/// Verify the selected container runtime daemon is reachable before launching a
/// command sandbox (`SandboxManager.assertCommandSandboxAvailable`).
pub async fn assert_command_sandbox_available(runtime: ContainerRuntime) -> Result<(), HostError> {
    assert_command_sandbox_available_with(runtime, run_bounded).await
}

fn invalid(message: impl Into<String>) -> HostError {
    HostError::Error(message.into())
}

fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part.as_os_str()),
        }
    }
    out
}

/// Resolve an existing ancestor canonically, then append the non-existing
/// suffix. Existing symlinks in the requested path are therefore always
/// resolved before the containment check.
fn canonical_candidate(path: &Path) -> io::Result<PathBuf> {
    if path.exists() {
        return std::fs::canonicalize(path);
    }
    let mut existing = path.to_path_buf();
    let mut suffix = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(|name| name.to_os_string()) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "path has no existing ancestor",
            ));
        };
        suffix.push(name);
        if !existing.pop() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "path has no existing ancestor",
            ));
        }
    }
    let mut resolved = std::fs::canonicalize(existing)?;
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn resolve_within(root: &Path, requested: &str) -> Result<PathBuf, HostError> {
    if requested.as_bytes().contains(&0) {
        return Err(invalid("Project path contains an invalid character."));
    }
    let joined = if Path::new(requested).is_absolute() {
        PathBuf::from(requested)
    } else {
        root.join(requested)
    };
    let candidate = canonical_candidate(&lexical(&joined))
        .map_err(|e| invalid(format!("Cannot resolve project path: {e}")))?;
    let candidate = lexical(&candidate);
    if candidate.strip_prefix(root).is_err() {
        return Err(invalid("Project path is outside the authorized root."));
    }
    Ok(candidate)
}

fn host_user_args() -> Vec<String> {
    #[cfg(unix)]
    {
        // Only Linux nonroot writable mounts need an explicit container user
        // and a writable HOME owned by that user.
        if std::env::consts::OS == "linux" {
            let uid = unsafe { libc::geteuid() };
            let gid = unsafe { libc::getegid() };
            if uid != 0 && gid != 0 {
                let home = std::env::var("HOME")
                    .ok()
                    .filter(|value| value.starts_with('/'))
                    .unwrap_or_else(|| "/home/jait".into());
                return vec![
                    "--user".into(),
                    format!("{uid}:{gid}"),
                    "--env".into(),
                    format!("HOME={home}"),
                    "--tmpfs".into(),
                    format!("{home}:rw,nosuid,nodev,uid={uid},gid={gid},mode={HOME_UID_MODE:o}"),
                ];
            }
        }
    }
    Vec::new()
}

fn apply_safe_environment(command: &mut tokio::process::Command) {
    command.env_clear();
    for key in [
        "PATH",
        "HOME",
        "TMPDIR",
        "DOCKER_HOST",
        "DOCKER_CONFIG",
        "DOCKER_TLS_VERIFY",
        "DOCKER_CERT_PATH",
        "XDG_RUNTIME_DIR",
        "SYSTEMROOT",
        "COMSPEC",
        "USERPROFILE",
        "TEMP",
        "TMP",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
}

/// Drain `reader` into a shared tail buffer (last `limit` bytes), so a
/// timeout can still return the output captured so far — the TS runner
/// resolves with the accumulated output alongside `timedOut: true`.
async fn read_tail_into<R: AsyncReadExt + Unpin>(
    mut reader: R,
    limit: usize,
    buffer: Arc<Mutex<Vec<u8>>>,
) {
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                let mut output = buffer.lock().unwrap_or_else(|e| e.into_inner());
                output.extend_from_slice(&chunk[..count]);
                if output.len() > limit {
                    let excess = output.len() - limit;
                    output.drain(..excess);
                }
            }
        }
    }
}

fn spawn_read_tail<R>(reader: Option<R>) -> (Arc<Mutex<Vec<u8>>>, tokio::task::JoinHandle<()>)
where
    R: AsyncReadExt + Unpin + Send + 'static,
{
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let task_buffer = Arc::clone(&buffer);
    let handle = tokio::spawn(async move {
        if let Some(reader) = reader {
            read_tail_into(reader, MAX_RUNNER_OUTPUT_BYTES, task_buffer).await;
        }
    });
    (buffer, handle)
}

fn take_tail(buffer: &Arc<Mutex<Vec<u8>>>) -> Vec<u8> {
    std::mem::take(&mut *buffer.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Combined stdout+stderr tail, capped at `MAX_RUNNER_OUTPUT_BYTES` bytes
/// from the front (lossy UTF-8 at the cut, as before).
fn combine_tails(mut out: Vec<u8>, err: &[u8]) -> String {
    out.extend_from_slice(err);
    if out.len() > MAX_RUNNER_OUTPUT_BYTES {
        out.drain(..out.len() - MAX_RUNNER_OUTPUT_BYTES);
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn kill_process_group(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        // SAFETY: `pid` is the leader this command spawned with `process_group(0)`, so
        // it names the group the guard owns; SIGKILL affects no memory in this process.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

async fn run_bounded(argv: Vec<String>, timeout_ms: u64) -> Result<RunnerResult, HostError> {
    let Some((program, arguments)) = argv.split_first() else {
        return Err(invalid("Sandbox runner requires an executable."));
    };
    let mut command = tokio::process::Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_safe_environment(&mut command);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|e| invalid(format!("Cannot run sandbox runtime: {e}")))?;
    let pid = child.id();
    // Drain stdout and stderr concurrently with process exit so large output
    // (> OS pipe buffer) cannot deadlock the child before timeout expires.
    // Readers write into shared tail buffers so a timeout still returns the
    // output captured so far, like the TS runner.
    let (out_buffer, out_handle) = spawn_read_tail(child.stdout.take());
    let (err_buffer, err_handle) = spawn_read_tail(child.stderr.take());
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms.max(1000));
    let timed_out_result =
        |out_buffer: &Arc<Mutex<Vec<u8>>>, err_buffer: &Arc<Mutex<Vec<u8>>>| RunnerResult {
            output: Utf16Text(
                combine_tails(take_tail(out_buffer), &take_tail(err_buffer))
                    .encode_utf16()
                    .collect(),
            ),
            exit_code: None,
            timed_out: true,
        };
    let status = match tokio::time::timeout_at(deadline, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            return Err(invalid(format!("Cannot wait for sandbox runtime: {error}")));
        }
        Err(_) => {
            // Kill the whole process group so a Docker CLI timeout cannot leave
            // a background child holding output pipes open.
            kill_process_group(pid);
            let _ = child.kill().await;
            let _ = child.wait().await;
            let _ = tokio::time::timeout(Duration::from_secs(1), async {
                tokio::join!(out_handle, err_handle)
            })
            .await;
            return Ok(timed_out_result(&out_buffer, &err_buffer));
        }
    };
    match tokio::time::timeout_at(deadline, async { tokio::join!(out_handle, err_handle) }).await {
        Ok(_) => Ok(RunnerResult {
            output: Utf16Text(
                combine_tails(take_tail(&out_buffer), &take_tail(&err_buffer))
                    .encode_utf16()
                    .collect(),
            ),
            exit_code: status.code().map(f64::from),
            timed_out: false,
        }),
        Err(_) => {
            kill_process_group(pid);
            let _ = child.kill().await;
            Ok(timed_out_result(&out_buffer, &err_buffer))
        }
    }
}

/// A sandbox host bound to one authorized project root.
pub struct SystemSandboxHost {
    root: PathBuf,
    owner: String,
    gateway: String,
    user_args: Vec<String>,
    suffix: AtomicU64,
}

impl SystemSandboxHost {
    /// Bind to an existing authorized root. `state_path` only contributes a
    /// stable gateway label identity; it is not written or exposed to callers.
    pub fn for_authorized_root(root: &Path, state_path: &Path) -> Result<Self, HostError> {
        let root = std::fs::canonicalize(root)
            .map_err(|e| invalid(format!("Cannot resolve authorized project root: {e}")))?;
        if !root.is_dir() {
            return Err(invalid("Authorized project root is not a directory."));
        }
        let host = SystemHost;
        let gateway = command_sandbox_gateway(&host, state_path)
            .map_err(|e| invalid(format!("Cannot resolve sandbox gateway identity: {e}")))?;
        let owner = command_sandbox_owner(&host);
        Ok(Self {
            root,
            owner,
            gateway,
            user_args: host_user_args(),
            suffix: AtomicU64::new(0),
        })
    }

    pub fn authorized_root(&self) -> &Path {
        &self.root
    }
}

impl Host for SystemSandboxHost {
    fn run(
        &self,
        argv: Vec<String>,
        timeout_ms: u64,
    ) -> BoxFuture<'static, Result<RunnerResult, HostError>> {
        Box::pin(run_bounded(argv, timeout_ms))
    }

    fn project_root(&self, requested: &str) -> Result<String, HostError> {
        if requested.is_empty() {
            return Ok(self.root.to_string_lossy().into_owned());
        }
        let resolved = resolve_within(&self.root, requested)?;
        Ok(resolved.to_string_lossy().into_owned())
    }

    fn mkdir_project(&self, authorized_root: &str) -> Result<(), HostError> {
        let resolved = resolve_within(&self.root, authorized_root)?;
        std::fs::create_dir_all(&resolved)
            .map_err(|e| invalid(format!("Cannot create project directory: {e}")))
    }

    fn worktree_mount_args(&self, authorized_root: &str) -> Result<Vec<String>, HostError> {
        let resolved = resolve_within(&self.root, authorized_root)?;
        worktree_git_mount_args(&resolved)
            .map_err(|e| invalid(format!("Cannot mount worktree metadata: {e}")))
    }

    fn unique_suffix(&self) -> String {
        let counter = self.suffix.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        format!("{:x}-{:x}-{:x}", std::process::id(), nanos, counter)
    }

    fn gateway(&self) -> String {
        self.gateway.clone()
    }

    fn owner(&self) -> String {
        self.owner.clone()
    }

    fn owner_alive(&self, owner: &str) -> bool {
        command_sandbox_owner_alive(&SystemHost, owner)
    }

    fn host_user_args(&self) -> Vec<String> {
        self.user_args.clone()
    }

    fn supervise(&self, task: BoxFuture<'static, Result<(), HostError>>) {
        tokio::spawn(async move {
            if let Err(error) = task.await {
                eprintln!("sandbox host supervision failed: {error:?}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "jait-sandbox-host-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::canonicalize(root).unwrap()
    }

    #[test]
    fn project_root_uses_authorized_root_and_rejects_escape() {
        let root = temp_root("root");
        let host = SystemSandboxHost::for_authorized_root(&root, &root).unwrap();
        assert_eq!(host.project_root("").unwrap(), root.to_string_lossy());
        let nested = host.project_root("src/app").unwrap();
        assert!(Path::new(&nested).starts_with(&root));
        assert!(host.project_root("../escape").is_err());
        let outside = std::env::temp_dir().join("outside");
        assert!(host.project_root(&outside.to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mkdir_project_creates_only_within_root() {
        let root = temp_root("mkdir");
        let host = SystemSandboxHost::for_authorized_root(&root, &root).unwrap();
        let created = host.mkdir_project("nested/dir");
        if let Err(error) = &created {
            eprintln!("mkdir_project returned: {error:?}");
        }
        assert!(created.is_ok());
        assert!(root.join("nested/dir").is_dir());
        assert!(host.mkdir_project("../outside").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn unique_suffix_is_distinct() {
        let root = temp_root("suffix");
        let host = SystemSandboxHost::for_authorized_root(&root, &root).unwrap();
        assert_ne!(host.unique_suffix(), host.unique_suffix());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn host_identity_and_user_args_are_bounded() {
        let root = temp_root("identity");
        let host = SystemSandboxHost::for_authorized_root(&root, &root).unwrap();
        assert_eq!(host.owner(), command_sandbox_owner(&SystemHost));
        assert_eq!(host.gateway().len(), 32);
        let args = host.host_user_args();
        if args.is_empty() {
            return;
        }
        assert_eq!(args[0], "--user");
        assert!(args[1].contains(':'));
        assert_eq!(args[2], "--env");
        assert!(args[3].starts_with("HOME=/"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bounded_runner_preserves_exit_code_and_combined_output() {
        let result = run_bounded(
            vec![
                "sh".into(),
                "-c".into(),
                "printf out; printf err >&2; exit 7".into(),
            ],
            5_000,
        )
        .await
        .unwrap();
        assert_eq!(result.exit_code, Some(7.0));
        assert!(!result.timed_out);
        let text = String::from_utf16_lossy(&result.output.0);
        assert!(text.contains("out") && text.contains("err"), "{text}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bounded_runner_drains_large_output_without_pipe_deadlock() {
        let result = run_bounded(
            vec![
                "sh".into(),
                "-c".into(),
                "dd if=/dev/zero bs=4096 count=80 2>/dev/null | tr '\\0' 'A'; printf 'TAIL_END'"
                    .into(),
            ],
            5_000,
        )
        .await
        .unwrap();
        assert_eq!(result.exit_code, Some(0.0));
        assert!(!result.timed_out);
        let text = String::from_utf16_lossy(&result.output.0);
        assert!(text.ends_with("TAIL_END"));
        assert!(text.len() <= MAX_RUNNER_OUTPUT_BYTES);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bounded_runner_times_out_and_stops_child() {
        let result = run_bounded(vec!["sh".into(), "-c".into(), "sleep 5".into()], 100)
            .await
            .unwrap();
        assert!(result.timed_out);
        assert_eq!(result.exit_code, None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bounded_runner_timeout_preserves_partial_output() {
        // The TS runner resolves with the accumulated output on timeout;
        // the tail buffers keep whatever stdout/stderr arrived first.
        let result = run_bounded(
            vec![
                "sh".into(),
                "-c".into(),
                "printf partial-out; printf partial-err >&2; sleep 5".into(),
            ],
            100,
        )
        .await
        .unwrap();
        assert!(result.timed_out);
        assert_eq!(result.exit_code, None);
        let text = String::from_utf16_lossy(&result.output.0);
        assert!(text.contains("partial-out"), "{text}");
        assert!(text.contains("partial-err"), "{text}");
    }

    #[tokio::test]
    async fn command_sandbox_health_check_reports_timeout_and_daemon_failure() {
        let ok = assert_command_sandbox_available_with(
            ContainerRuntime::Docker,
            |argv, ms| async move {
                assert_eq!(
                    argv,
                    vec!["docker", "info", "--format", "{{.ServerVersion}}"]
                );
                assert_eq!(ms, COMMAND_SANDBOX_HEALTH_TIMEOUT_MS);
                Ok(RunnerResult {
                    output: Utf16Text("27.0.0".encode_utf16().collect()),
                    exit_code: Some(0.0),
                    timed_out: false,
                })
            },
        )
        .await;
        assert!(ok.is_ok());

        let failed =
            assert_command_sandbox_available_with(ContainerRuntime::Podman, |argv, _| async move {
                assert_eq!(argv[0], "podman");
                Ok(RunnerResult {
                    output: Utf16Text("cannot connect".encode_utf16().collect()),
                    exit_code: Some(1.0),
                    timed_out: false,
                })
            })
            .await
            .unwrap_err();
        assert!(format!("{failed:?}").contains("cannot connect"));
        assert!(format!("{failed:?}").contains("Settings → General"));

        let timed_out =
            assert_command_sandbox_available_with(ContainerRuntime::Docker, |_, _| async move {
                Ok(RunnerResult {
                    output: Utf16Text(Vec::new()),
                    exit_code: None,
                    timed_out: true,
                })
            })
            .await
            .unwrap_err();
        assert!(format!("{timed_out:?}").contains("timed out"));

        // TS `runDockerProcess` JS-trims the reason and substitutes
        // "(no output)" when nothing remains (BOM trims, NEL does not).
        let silent =
            assert_command_sandbox_available_with(ContainerRuntime::Docker, |_, _| async move {
                Ok(RunnerResult {
                    output: Utf16Text("\u{feff} \u{feff}".encode_utf16().collect()),
                    exit_code: Some(1.0),
                    timed_out: false,
                })
            })
            .await
            .unwrap_err();
        assert!(format!("{silent:?}").contains("(no output)"));

        let nel =
            assert_command_sandbox_available_with(ContainerRuntime::Docker, |_, _| async move {
                Ok(RunnerResult {
                    output: Utf16Text("\u{85}daemon down".encode_utf16().collect()),
                    exit_code: Some(1.0),
                    timed_out: false,
                })
            })
            .await
            .unwrap_err();
        // Debug formatting escapes the control character we need to assert.
        assert!(matches!(nel, HostError::Error(reason) if reason.contains("\u{85}daemon down")));
    }
}
