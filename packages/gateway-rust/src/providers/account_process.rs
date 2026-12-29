//! A local saved provider account has a different authority from a gateway
//! command. Its HOME is a verified directory descriptor. Never run the command
//! directly when that descriptor cannot be bound into the child namespace.
use super::provider_isolation::AgentIsolationKind;
#[cfg(target_os = "linux")]
use super::provider_isolation::{resolve_agent_spawn_spec, unique_scope_key};
use crate::{
    execution::process_runner::ProcessCancellation, services::provider_accounts::AccountHomeLease,
};
use std::{
    io,
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex},
};
use tokio::{
    process::{Child, Command},
    sync::{OwnedSemaphorePermit, Semaphore, oneshot},
};

pub(crate) const WORKSPACE: &str = "/work";
const UNAVAILABLE: &str = "Isolated account execution is unavailable on this gateway";
const FENCED: &str = "Provider account is no longer active";
// One permit follows every process including probes. Account deletion closes
// admission first and then waits for every permit, including cancelled requests.
const PERMITS: u32 = 64;

#[derive(Clone)]
pub(crate) struct AccountScope(Arc<State>);
struct State {
    home: Mutex<Option<AccountHomeLease>>,
    permits: Arc<Semaphore>,
    closing: ProcessCancellation,
}

impl AccountScope {
    pub(crate) fn identity_key(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }
    pub(crate) fn new(home: AccountHomeLease) -> Self {
        Self(Arc::new(State {
            home: Mutex::new(Some(home)),
            permits: Arc::new(Semaphore::new(PERMITS as usize)),
            closing: ProcessCancellation::default(),
        }))
    }
    pub(crate) fn verify(&self) -> Result<(), String> {
        let home = self.0.home.lock().map_err(|_| FENCED)?;
        if self.0.closing.is_cancelled() {
            return Err(FENCED.into());
        }
        home.as_ref().ok_or(FENCED)?.verify()
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn with_home<T>(
        &self,
        read: impl FnOnce(crate::security::scoped_file::ScopedFileRoot) -> Option<T>,
    ) -> Option<T> {
        let _permit = self.0.permits.try_acquire().ok()?;
        let directory = {
            let home = self.0.home.lock().ok()?;
            if self.0.closing.is_cancelled() {
                return None;
            }
            home.as_ref()?.directory().ok()?
        };
        let value =
            read(crate::security::scoped_file::ScopedFileRoot::from_directory(directory).ok()?)?;
        self.verify().ok()?;
        Some(value)
    }

    pub(crate) async fn quiesce(&self) -> Result<(), String> {
        self.0.closing.cancel();
        let _all = self
            .0
            .permits
            .acquire_many(PERMITS)
            .await
            .map_err(|_| FENCED)?;
        self.0.home.lock().map_err(|_| FENCED)?.take();
        Ok(())
    }
    /// Login methods come from the agent. They may invoke a program inside the
    /// namespace but cannot cause any additional host file to be mounted.
    pub(crate) fn prepare_auth(
        &self,
        command: &str,
        args: &[String],
        env: &super::provider_auth::AuthEnvironment,
        kind: AgentIsolationKind,
    ) -> Result<Prepared, String> {
        let path = std::path::Path::new(command);
        if path.is_absolute()
            && !["/usr", "/bin", "/sbin"]
                .iter()
                .any(|root| path.starts_with(root))
        {
            return Err(UNAVAILABLE.into());
        }
        let env = env
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_ref()?.clone())))
            .collect::<Vec<_>>();
        self.prepare(command, args, &env, kind)
    }
    pub(crate) fn prepare(
        &self,
        command: &str,
        args: &[String],
        env: &[(String, String)],
        kind: AgentIsolationKind,
    ) -> Result<Prepared, String> {
        self.prepare_invocation(command, Some(args), env, kind, None)
    }

    /// The caller can only request a binding for the admitted writing attempt.
    /// Chat, login and model discovery always receive an empty /work.
    pub(crate) fn prepare_agent(
        &self,
        command: &str,
        args: &[String],
        env: &[(String, String)],
        task: Option<&crate::runtime::plan_integration::workspace::Workspace>,
    ) -> Result<Prepared, String> {
        self.prepare_invocation(command, Some(args), env, AgentIsolationKind::Agent, task)
    }

    // None checks executable access inside the namespace without running the
    // provider. Some(&[]) launches the provider with no arguments.
    fn prepare_invocation(
        &self,
        command: &str,
        args: Option<&[String]>,
        env: &[(String, String)],
        kind: AgentIsolationKind,
        task: Option<&crate::runtime::plan_integration::workspace::Workspace>,
    ) -> Result<Prepared, String> {
        self.verify()?;
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (command, args, env, kind, task);
            Err(UNAVAILABLE.into())
        }
        #[cfg(target_os = "linux")]
        {
            let permit = self
                .0
                .permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| "Provider account is busy")?;
            let work = task.map(|w| w.task_directory()).transpose()?;
            let home = self.0.home.lock().map_err(|_| FENCED)?;
            if self.0.closing.is_cancelled() {
                return Err(FENCED.into());
            }
            let dir = home.as_ref().ok_or(FENCED)?.directory()?;
            let (command, scope_unit, lifetime) =
                linux::command(command, args, env, kind, dir, work).map_err(|_| UNAVAILABLE)?;
            Ok(Prepared {
                command,
                scope_unit,
                guard: Guard {
                    permit,
                    closing: self.0.closing.clone(),
                    lifetime,
                },
            })
        }
    }
    /// A valid directory by itself says nothing about kernel support for
    /// user namespaces. Probe the actual launch path, without starting an agent.
    pub(crate) async fn available(&self, executable: &str) -> Result<(), String> {
        let Prepared {
            mut command, guard, ..
        } = self.prepare_invocation(executable, None, &[], AgentIsolationKind::Probe, None)?;
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| UNAVAILABLE)?;
        drop(command);
        let mut child = guard.supervise(child);
        match tokio::time::timeout(std::time::Duration::from_secs(5), child.wait()).await {
            Ok(Ok(status)) if status.success() => self.verify(),
            _ => Err(UNAVAILABLE.into()),
        }
    }
}

pub(crate) struct Prepared {
    pub(crate) command: Command,
    pub(crate) scope_unit: Option<String>,
    pub(crate) guard: Guard,
}

pub(crate) struct Guard {
    permit: OwnedSemaphorePermit,
    closing: ProcessCancellation,
    #[cfg(target_os = "linux")]
    lifetime: tokio::net::UnixStream,
}

impl Guard {
    pub(crate) fn closing(&self) -> ProcessCancellation {
        self.closing.clone()
    }
    pub(crate) async fn finish(self, reaped: bool) {
        // bwrap's PID-namespace init retains the sync descriptor until its
        // process tree exits. A failed wait cannot authorize deleting HOME.
        #[cfg(target_os = "linux")]
        let drained = {
            let mut lifetime = self.lifetime;
            tokio::io::copy(&mut lifetime, &mut tokio::io::sink())
                .await
                .is_ok()
        };
        #[cfg(not(target_os = "linux"))]
        let drained = true;
        if !drained || !reaped {
            self.closing.cancel();
            self.permit.forget();
        }
    }

    /// Transfer the permit to a reaper separate from the caller. Dropping a
    /// stream, aborting a model probe, or cancelling deletion cannot orphan it.
    pub(crate) fn supervise(self, mut child: Child) -> AccountChild {
        let stop = ProcessCancellation::default();
        let cancelled = stop.clone();
        let (sender, finished) = oneshot::channel();
        tokio::spawn(async move {
            let status = tokio::select! {
                status=child.wait()=>status,
                _=async {tokio::select!{_=cancelled.wait_cancelled()=>{}, _=self.closing.wait_cancelled()=>{}}}=>{
                    #[cfg(unix)]
                    if let Some(pid)=child.id(){
                        // SAFETY: this child owns a separate group and has not been reaped.
                        unsafe {libc::kill(-(pid as libc::pid_t),libc::SIGKILL);}
                    }
                    let _=child.start_kill();
                    child.wait().await
                }
            };
            self.finish(status.is_ok()).await;
            let _ = sender.send(status);
        });
        AccountChild {
            stop,
            finished,
            status: None,
        }
    }
}

pub(crate) struct AccountChild {
    stop: ProcessCancellation,
    finished: oneshot::Receiver<io::Result<ExitStatus>>,
    status: Option<ExitStatus>,
}
impl Drop for AccountChild {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl AccountChild {
    pub(crate) fn stop(&self) {
        self.stop.cancel()
    }
    pub(crate) async fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        let status = (&mut self.finished)
            .await
            .map_err(|_| io::Error::other(UNAVAILABLE))??;
        self.status = Some(status);
        Ok(status)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        collections::BTreeMap,
        fs::File,
        io::{Seek, Write},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::net::UnixStream,
        },
        path::Path,
    };
    const BWRAP: &str = "/usr/bin/bwrap";
    const HOME: &str = "/home/agent";
    const PATH: &str = "/usr/local/bin:/usr/bin:/bin";
    const BINARY_ROOT_KEY: &str = "JAIT_ACP_BINARY_ROOT";
    const BINARY_ROOT: &str = "/home/agent/.jait/acp-agents";
    const PACKAGED_LAUNCHER: &str = "dist/providers/acp-binary-launcher.js";
    const SANDBOX_PACKAGE: &str = "/opt/jait-provider/gateway";

    // The local switch supervisor supplies the packaged Node launcher in its
    // operator-defined ACP registry. Its relative import and ESM package marker
    // must resolve in the namespace, without exposing the release directory.
    fn bind_registry_launcher(
        executable: &Path,
        args: Option<&[String]>,
        flags: &mut Vec<String>,
    ) -> io::Result<Option<String>> {
        let Some(script) = args.and_then(|args| args.first()).map(Path::new) else {
            return Ok(None);
        };
        if executable.file_name() != Some(std::ffi::OsStr::new("node"))
            || !script.is_absolute()
            || !script.ends_with(PACKAGED_LAUNCHER)
        {
            return Ok(None);
        }
        let package = script.ancestors().nth(3).expect("packaged launcher path");
        for path in [PACKAGED_LAUNCHER, "dist/state-directory.js", "package.json"] {
            let source = package.join(path);
            if !source.is_file() {
                return Err(io::Error::other(UNAVAILABLE));
            }
            flags.extend([
                "--ro-bind".into(),
                source
                    .to_str()
                    .ok_or_else(|| io::Error::other(UNAVAILABLE))?
                    .into(),
                format!("{SANDBOX_PACKAGE}/{path}"),
            ]);
        }
        Ok(Some(format!("{SANDBOX_PACKAGE}/{PACKAGED_LAUNCHER}")))
    }

    fn environment(configured: &[(String, String)], registry_launcher: bool) -> io::Result<File> {
        let mut env = BTreeMap::new();
        for (k, v) in configured {
            if k.is_empty() || k.contains(['=', '\0']) || v.contains('\0') {
                return Err(io::Error::other(UNAVAILABLE));
            }
            if k != "JAIT_ACP_PROVIDERS" && k != "JAIT_ACP_ACCOUNT_DEFINITIONS" {
                env.insert(k.as_str(), v.as_str());
            }
        }
        // Child-local paths are independent of host account pathnames. No
        // inherited gateway environment or paths supplied by an HTTP client.
        for (key, value) in [
            ("HOME", HOME),
            ("USERPROFILE", HOME),
            ("XDG_CONFIG_HOME", "/home/agent/.config"),
            ("XDG_CACHE_HOME", "/home/agent/.cache"),
            ("XDG_DATA_HOME", "/home/agent/.local/share"),
            ("NPM_CONFIG_CACHE", "/home/agent/.npm"),
            ("TMPDIR", "/tmp"),
            ("PATH", PATH),
        ] {
            env.insert(key, value);
        }
        if registry_launcher {
            env.insert(BINARY_ROOT_KEY, BINARY_ROOT);
        }
        if env.contains_key("CODEX_HOME") {
            env.insert("CODEX_HOME", HOME);
        }
        if env.contains_key("CLAUDE_CONFIG_DIR") {
            env.insert("CLAUDE_CONFIG_DIR", "/home/agent/.claude");
        }
        // --args consumes a NUL-delimited descriptor. Credentials must not
        // appear in ps output, logs, or the environment of the host wrapper.
        // SAFETY: constant NUL-terminated name, no borrowed input retained.
        let fd = unsafe { libc::memfd_create(c"jait-account-env".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: memfd_create returned a new, owned descriptor.
        let mut file = unsafe { File::from_raw_fd(fd) };
        for (key, value) in env {
            file.write_all(b"--setenv\0")?;
            file.write_all(key.as_bytes())?;
            file.write_all(&[0])?;
            file.write_all(value.as_bytes())?;
            file.write_all(&[0])?;
        }
        file.rewind()?;
        Ok(file)
    }

    pub(super) fn command(
        executable: &str,
        args: Option<&[String]>,
        env: &[(String, String)],
        kind: AgentIsolationKind,
        home: File,
        work: Option<File>,
    ) -> io::Result<(Command, Option<String>, tokio::net::UnixStream)> {
        let (parent, init) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        let lifetime = tokio::net::UnixStream::from_std(parent)?;
        let mut flags: Vec<String> = [
            "--unshare-user",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--die-with-parent",
            "--clearenv",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        if let Some(dir) = &work {
            if kind != AgentIsolationKind::Agent || args.is_none() || !dir.metadata()?.is_dir() {
                return Err(io::Error::other(UNAVAILABLE));
            }
            flags.extend([
                "--bind-fd".into(),
                dir.as_raw_fd().to_string(),
                WORKSPACE.into(),
            ]);
        } else {
            flags.extend(["--dir".into(), WORKSPACE.into()]);
        }
        flags.extend(["--chdir".into(), WORKSPACE.into()]);
        for path in [
            "/usr",
            "/bin",
            "/lib",
            "/lib64",
            "/sbin",
            "/etc/alternatives",
            "/etc/ssl",
            "/etc/ca-certificates",
            "/etc/nsswitch.conf",
            "/etc/resolv.conf",
            "/etc/hosts",
            "/etc/ld.so.cache",
            "/etc/localtime",
        ] {
            flags.extend(["--ro-bind-try".into(), path.into(), path.into()]);
        }
        // Only the operator's configured executable is exposed outside the
        // system roots. Only writing workflows bind their isolated task directory.
        let path = Path::new(executable);
        let mut program = executable.to_owned();
        if path.is_absolute()
            && !["/usr", "/bin", "/sbin"]
                .iter()
                .any(|root| path.starts_with(root))
        {
            if !path.is_file() {
                return Err(io::Error::other(UNAVAILABLE));
            }
            program = "/opt/jait-provider/agent".into();
            flags.extend(["--ro-bind".into(), executable.into(), program.clone()]);
        } else if !path.is_absolute() && path.components().count() != 1 {
            return Err(io::Error::other(UNAVAILABLE));
        }
        let launcher = bind_registry_launcher(path, args, &mut flags)?;
        let options = environment(env, launcher.is_some())?;
        flags.extend([
            "--bind-fd".into(),
            home.as_raw_fd().to_string(),
            HOME.into(),
            "--sync-fd".into(),
            init.as_raw_fd().to_string(),
            "--args".into(),
            options.as_raw_fd().to_string(),
            "--".into(),
        ]);
        if let Some(args) = args {
            flags.push(program);
            if let Some(launcher) = launcher {
                flags.push(launcher);
                flags.extend_from_slice(&args[1..]);
            } else {
                flags.extend_from_slice(args);
            }
        } else {
            // Pass paths as positional arguments only. Shell builtins, aliases
            // and directories cannot satisfy an exec-style availability check.
            flags.extend([
                "/bin/sh".into(),
                "-c".into(),
                r#"for file do if [ -f "$file" ] && [ -x "$file" ]; then exit 0; fi; done; exit 1"#
                    .into(),
                "jait-provider-check".into(),
            ]);
            if path.is_absolute() {
                flags.push(program);
            } else {
                flags.extend(PATH.split(':').map(|dir| format!("{dir}/{program}")));
            }
        }
        let spec = resolve_agent_spawn_spec(BWRAP, &flags, &unique_scope_key("account"), kind);
        let mut cmd = Command::new(spec.command);
        cmd.env_clear()
            .current_dir("/")
            .args(spec.args)
            .kill_on_drop(true);
        // A terminal becomes a session leader itself when attaching its PTY.
        if kind != AgentIsolationKind::Terminal {
            cmd.process_group(0);
        }
        if spec.scope_unit.is_some() {
            for key in ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"] {
                if let Some(value) = std::env::var_os(key) {
                    cmd.env(key, value);
                }
            }
        }
        // SAFETY: descriptors remain owned by the command through fork. Only
        // async-signal-safe fcntl is used in the child, never in the parent.
        unsafe {
            cmd.pre_exec(move || {
                for fd in [home.as_raw_fd(), init.as_raw_fd(), options.as_raw_fd()]
                    .into_iter()
                    .chain(work.as_ref().map(AsRawFd::as_raw_fd))
                {
                    if fd < 3 || libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        Ok((cmd, spec.scope_unit, lifetime))
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{io::Read, time::Duration};
        use tokio::time::timeout;

        #[test]
        fn acp_account_environment_rebases_all_credential_paths_and_excludes_registry() {
            let mut env = environment(
                &[
                    ("HOME".into(), "/host/owner".into()),
                    ("CODEX_HOME".into(), "/host/codex".into()),
                    ("CLAUDE_CONFIG_DIR".into(), "/host/claude".into()),
                    ("NPM_CONFIG_CACHE".into(), "/host/cache".into()),
                    ("JAIT_ACP_PROVIDERS".into(), "other-provider".into()),
                    ("REQUIRED".into(), "for-agent".into()),
                    (BINARY_ROOT_KEY.into(), "/host/binary-cache".into()),
                ],
                true,
            )
            .unwrap();
            let mut data = String::new();
            env.read_to_string(&mut data).unwrap();
            assert!(data.contains("--setenv\0HOME\0/home/agent\0"));
            assert!(data.contains("--setenv\0CODEX_HOME\0/home/agent\0"));
            assert!(data.contains("--setenv\0REQUIRED\0for-agent\0"));
            assert!(!data.contains("/host/") && !data.contains("other-provider"));
            assert!(
                data.contains("--setenv\0JAIT_ACP_BINARY_ROOT\0/home/agent/.jait/acp-agents\0")
            );
            assert!(environment(&[("BAD".into(), "bad\0--bind".into())], false).is_err());
        }

        #[tokio::test]
        async fn plan_tools_acp_account_only_binds_the_assigned_workflow_directory() {
            let home = File::open(".").unwrap();
            let working = File::open("src").unwrap();
            let fd = working.as_raw_fd().to_string();
            let (child, _, _guard) = command(
                "true",
                Some(&[]),
                &[],
                AgentIsolationKind::Agent,
                home,
                Some(working),
            )
            .unwrap();
            let args = child
                .as_std()
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(args.iter().filter(|v| **v == "--bind-fd").count(), 2);
            assert!(
                args.windows(3)
                    .any(|x| x == ["--bind-fd", fd.as_str(), WORKSPACE])
            );
            assert!(args.windows(2).any(|x| x == ["--chdir", WORKSPACE]));
            assert!(!args.iter().any(|a| matches!(*a, "src" | "--dir")));
            for (kind, args) in [
                (AgentIsolationKind::Probe, Some(&[] as &[String])),
                (AgentIsolationKind::Agent, None),
            ] {
                assert!(
                    command(
                        "true",
                        args,
                        &[],
                        kind,
                        File::open(".").unwrap(),
                        Some(File::open("src").unwrap())
                    )
                    .is_err()
                );
            }
        }

        #[tokio::test]
        async fn acp_account_bubblewrap_isolates_home_work_and_processes() {
            // Hosts without bubblewrap cannot run the check at all. Hosts that
            // deny unprivileged user namespaces (for example Ubuntu's AppArmor
            // restriction) are handled below: the launch must fail closed and
            // never execute the provider unsandboxed.
            if !std::path::Path::new("/usr/bin/bwrap").exists() {
                eprintln!("bubblewrap not installed; isolation check skipped");
                return;
            }
            let artifacts = std::env::var_os("JAIT_PREVIEW_TEST_ARTIFACTS")
                .expect("run the isolation check with packages/gateway-rust/run.mjs");
            struct Fixture(std::path::PathBuf);
            impl Drop for Fixture {
                fn drop(&mut self) {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
            let path = std::path::PathBuf::from(artifacts).join(format!(
                "private-account-isolation-{}",
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir(&path).unwrap();
            let fixture = Fixture(path);
            let home = fixture.0.join("account");
            let work = fixture.0.join("work");
            let other = fixture.0.join("other-account");
            for path in [&home, &work, &other] {
                std::fs::create_dir(path).unwrap();
            }
            std::fs::write(home.join("fixture"), "account-marker").unwrap();
            std::fs::write(work.join("fixture"), "work-marker").unwrap();
            std::fs::write(other.join("fixture"), "other-marker").unwrap();
            let host_user_namespace = std::fs::read_link("/proc/self/ns/user").unwrap();
            let host_pid_namespace = std::fs::read_link("/proc/self/ns/pid").unwrap();
            let args = [
                "-eu".into(),
                "-c".into(),
                r#"
                    test "$HOME" = /home/agent
                    test "$(cat "$HOME/fixture")" = account-marker
                    test "$PWD" = /work
                    test "$(cat fixture)" = work-marker
                    test ! -e "$1"
                    user_ns=$(readlink /proc/self/ns/user)
                    pid_ns=$(readlink /proc/self/ns/pid)
                    test "$user_ns" != "$2"
                    test "$pid_ns" != "$3"
                    printf scoped > "$HOME/result"
                "#
                .into(),
                "account-isolation-test".into(),
                other
                    .join("fixture")
                    .into_os_string()
                    .into_string()
                    .unwrap(),
                host_user_namespace.into_os_string().into_string().unwrap(),
                host_pid_namespace.into_os_string().into_string().unwrap(),
            ];
            let (mut child, _, mut lifetime) = command(
                "/bin/sh",
                Some(&args),
                &[],
                AgentIsolationKind::Agent,
                File::open(&home).unwrap(),
                Some(File::open(&work).unwrap()),
            )
            .unwrap();
            let output = timeout(Duration::from_secs(10), child.output())
                .await
                .expect("bubblewrap did not exit")
                .unwrap();
            drop(child);
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                // Bubblewrap itself refused to create the user namespace
                // (the host kernel/AppArmor policy, not the sandbox script):
                // the provider must not run at all, in or out of the sandbox.
                assert!(
                    stderr.contains("Permission denied")
                        && (stderr.contains("uid map")
                            || stderr.contains("user namespace")
                            || stderr.contains("namespace")),
                    "bubblewrap launch failed for an unexpected reason: {stderr}"
                );
                assert!(
                    !home.join("result").exists(),
                    "provider ran despite bubblewrap refusing the namespace"
                );
                eprintln!(
                    "host denies bubblewrap user namespaces; verified fail-closed launch: {stderr}"
                );
                return;
            }
            timeout(
                Duration::from_secs(5),
                tokio::io::copy(&mut lifetime, &mut tokio::io::sink()),
            )
            .await
            .expect("bubblewrap retained its lifetime descriptor")
            .unwrap();
            assert_eq!(
                std::fs::read_to_string(home.join("result")).unwrap(),
                "scoped"
            );
            assert!(!other.join("result").exists());
        }

        #[tokio::test]
        async fn acp_account_launch_keeps_credentials_out_of_wrapper_arguments() {
            let (command, _, _lifetime) = command(
                "/usr/bin/true",
                Some(&[]),
                &[("API_KEY".into(), "fixture-private".into())],
                AgentIsolationKind::Probe,
                File::open(".").unwrap(),
                None,
            )
            .unwrap();
            let args = command
                .as_std()
                .get_args()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>();
            for option in [
                "--bind-fd",
                "--sync-fd",
                "--args",
                "--unshare-pid",
                "--die-with-parent",
                "--clearenv",
            ] {
                assert!(args.iter().any(|arg| arg == option));
            }
            assert_eq!(args.iter().filter(|v| **v == "--bind-fd").count(), 1);
            assert!(args.windows(2).any(|x| x == ["--dir", WORKSPACE]));
            assert!(!args.iter().any(|arg| arg.contains("fixture-private")));
            assert!(!command.as_std().get_envs().any(|(key, _)| key == "API_KEY"));
        }

        #[tokio::test]
        async fn acp_account_probe_checks_files_without_executing_the_provider() {
            for (name, installed) in [
                ("true", true),
                ("/usr/bin/false", true),
                ("/usr/bin", false),
                ("not-installed-jait-provider", false),
                ("missing; exit 0", false),
            ] {
                let (probe, _, _lifetime) = command(
                    name,
                    None,
                    &[],
                    AgentIsolationKind::Probe,
                    File::open(".").unwrap(),
                    None,
                )
                .unwrap();
                // Exercise the exact inner check even on builders that deny namespaces.
                let mut args = probe.as_std().get_args().skip_while(|a| *a != "/bin/sh");
                let status = Command::new(args.next().unwrap())
                    .args(args)
                    .env_clear()
                    .status()
                    .await
                    .unwrap();
                assert_eq!(status.success(), installed, "{name}");
            }
        }

        #[tokio::test]
        async fn acp_account_deletion_waits_for_direct_child_and_namespace_lifetime() {
            let permits = Arc::new(Semaphore::new(1));
            let closing = ProcessCancellation::default();
            let (lifetime, init) = tokio::net::UnixStream::pair().unwrap();
            let guard = Guard {
                permit: permits.clone().try_acquire_owned().unwrap(),
                closing: closing.clone(),
                lifetime,
            };
            let child = Command::new("/bin/sleep")
                .arg("30")
                .process_group(0)
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let mut child = guard.supervise(child);
            closing.cancel();
            assert!(
                timeout(Duration::from_millis(40), child.wait())
                    .await
                    .is_err()
            );
            assert_eq!(permits.available_permits(), 0);
            drop(init);
            let status = timeout(Duration::from_secs(5), child.wait())
                .await
                .unwrap()
                .unwrap();
            assert!(!status.success());
            assert_eq!(status, child.wait().await.unwrap());
            assert_eq!(permits.available_permits(), 1);
        }
    }
}
