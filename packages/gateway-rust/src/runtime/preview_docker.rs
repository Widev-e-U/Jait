//! Gateway-local Docker subprocesses and retained teardown for preview leases.
use super::command::{CommandSpec, run_command};
use crate::{
    security::sandbox_manager::{PreviewDockerHost, docker_socket_endpoint},
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};
use tokio::{
    process::Command,
    sync::{Semaphore, watch},
};

const MAX_BUFFER: usize = 256 * 1024;
const MAX_COMMAND_MS: u64 = 30_000;

struct DockerWorkdir(PathBuf);

impl Drop for DockerWorkdir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

struct PreviewTask(watch::Sender<usize>);

impl Drop for PreviewTask {
    fn drop(&mut self) {
        self.0.send_modify(|pending| *pending -= 1);
    }
}

pub struct LocalPreviewDockerHost {
    executable: String,
    workdir: Arc<DockerWorkdir>,
    endpoint: String,
    commands: Arc<Semaphore>,
    pending: watch::Sender<usize>,
}

impl LocalPreviewDockerHost {
    /// Accept only bootstrap-owned paths. Allocate a private, initially empty
    /// Docker config and working directory under the gateway-owned state path.
    pub fn new(executable: &Path, state_dir: &Path, socket: &Path) -> Result<Self, HostError> {
        if !executable.is_absolute() || !state_dir.is_absolute() {
            return Err(HostError::Error(
                "Preview Docker paths must be absolute".into(),
            ));
        }
        let endpoint = docker_socket_endpoint(socket)?;
        let executable = fs::canonicalize(executable).map_err(path_error)?;
        let executable = executable
            .to_str()
            .filter(|_| executable.is_file())
            .ok_or_else(|| HostError::Error("Invalid preview Docker executable".into()))?
            .to_owned();
        let workdir = fs::canonicalize(state_dir)
            .map_err(path_error)?
            .join(format!("preview-docker-{}", uuid::Uuid::new_v4()));
        if workdir.to_str().is_none() {
            return Err(HostError::Error("Invalid preview Docker state path".into()));
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&workdir)
            .map_err(path_error)?;
        Ok(Self {
            executable,
            workdir: Arc::new(DockerWorkdir(workdir)),
            endpoint,
            commands: Arc::new(Semaphore::new(4)),
            pending: watch::Sender::new(0),
        })
    }

    /// After closing launch admission, quiescing callers and releasing their
    /// leases, wait for retained launches and any teardown they submit.
    pub async fn drain(&self) {
        let _ = self
            .pending
            .subscribe()
            .wait_for(|pending| *pending == 0)
            .await;
    }
}

fn path_error(error: std::io::Error) -> HostError {
    HostError::Error(format!("Preview Docker path: {error}"))
}

impl PreviewDockerHost for LocalPreviewDockerHost {
    fn run_docker(
        &self,
        args: Vec<String>,
        timeout_ms: u64,
    ) -> BoxFuture<'static, Result<String, HostError>> {
        let permitted = matches!(args.as_slice(), [flag, endpoint, verb, ..]
            if flag == "--host"
                && endpoint == &self.endpoint
                && matches!(verb.as_str(), "create" | "inspect" | "start" | "rm"));
        if !permitted {
            return Box::pin(async {
                Err(HostError::Error("Invalid preview Docker command".into()))
            });
        }
        let workdir = self.workdir.clone();
        let mut argv = vec![
            "--config".into(),
            workdir.0.to_str().expect("validated UTF-8").into(),
        ];
        argv.extend(args);
        let spec = CommandSpec {
            program: self.executable.clone(),
            args: argv,
            timeout_ms: timeout_ms.min(MAX_COMMAND_MS),
            max_buffer: MAX_BUFFER,
        };
        let commands = self.commands.clone();
        Box::pin(async move {
            let _permit = commands
                .acquire()
                .await
                .expect("preview command semaphore stays open");
            let mut command = Command::new(&spec.program);
            command
                .env_clear()
                .current_dir(&workdir.0)
                .stdin(Stdio::null());
            run_command(&spec, command)
                .await
                .map(|output| output.stdout)
                .map_err(|error| HostError::Error(error.message))
        })
    }

    fn supervise_preview(&self, task: BoxFuture<'static, Result<(), HostError>>) {
        let tracked = PreviewTask(self.pending.clone());
        self.pending.send_modify(|pending| *pending += 1);
        tokio::spawn(async move {
            let _tracked = tracked;
            if let Err(error) = task.await {
                eprintln!("Preview Docker cleanup failed: {error:?}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, task::Poll, time::Duration};
    use tokio::sync::oneshot;

    const SOCKET: &str = "/run/jait preview/docker.sock";
    const ENDPOINT: &str = "unix:///run/jait preview/docker.sock";

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .canonicalize()
                .unwrap()
                .join(".jait/artifacts/disposable")
                .join(format!("preview-docker-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let executable = root.join("fake docker");
            fs::write(
                &executable,
                r#"#!/bin/sh
set -eu
[ "$1" = '--config' ]
[ "$2" = "$(pwd -P)" ]
[ ! -e config.json ]
[ "$3" = '--host' ]
[ "$4" = 'unix:///run/jait preview/docker.sock' ]
[ -z "${DOCKER_HOST+x}${DOCKER_CONTEXT+x}${DOCKER_CONFIG+x}${HOME+x}${HTTPS_PROXY+x}" ]
if read -r line; then exit 67; fi
case "$5" in
    inspect) printf '%s' "$6" ;;
    create) /usr/bin/head -c 262145 /dev/zero ;;
    start) exec /bin/sleep 30 ;;
    rm) printf 'No such container\n' >&2; exit 1 ;;
    *) exit 68 ;;
esac
"#,
            )
            .unwrap();
            fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).unwrap();
            Self(root)
        }

        fn host(&self) -> LocalPreviewDockerHost {
            LocalPreviewDockerHost::new(&self.0.join("fake docker"), &self.0, Path::new(SOCKET))
                .unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn args(verb: &str, reference: &str) -> Vec<String> {
        ["--host", ENDPOINT, verb, reference]
            .map(str::to_owned)
            .into()
    }

    #[tokio::test]
    async fn uses_scoped_argv_config_and_working_directory() {
        let fixture = Fixture::new();
        let host = fixture.host();
        let workdir = host.workdir.0.clone();
        assert_eq!(
            fs::metadata(&workdir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            host.run_docker(args("inspect", "id with spaces"), 2_000)
                .await,
            Ok("id with spaces".into())
        );
        let mut wrong_host = args("inspect", "id");
        wrong_host[1] = "tcp://127.0.0.1:2375".into();
        for rejected in [wrong_host, args("context", "id")] {
            assert_eq!(
                host.run_docker(rejected, 2_000).await,
                Err(HostError::Error("Invalid preview Docker command".into()))
            );
        }
        drop(host);
        assert!(!workdir.exists());
    }

    #[tokio::test]
    async fn bounds_output_and_time_and_preserves_docker_failure() {
        let fixture = Fixture::new();
        let host = fixture.host();
        assert_eq!(
            host.run_docker(args("create", "image"), 2_000).await,
            Err(HostError::Error("stdout maxBuffer length exceeded".into()))
        );
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            host.run_docker(args("start", "id"), 50),
        )
        .await
        .expect("subprocess is cancelled on timeout");
        assert!(
            matches!(result, Err(HostError::Error(message)) if message.starts_with("Command failed:"))
        );
        let result = host.run_docker(args("rm", "id"), 2_000).await;
        assert!(
            matches!(result, Err(HostError::Error(message)) if message.ends_with("No such container\n"))
        );
    }

    #[tokio::test]
    async fn drains_teardown_submitted_by_an_in_flight_task() {
        let fixture = Fixture::new();
        let host = Arc::new(fixture.host());
        let (finish_launch, launch) = oneshot::channel();
        let (teardown_started, teardown) = oneshot::channel();
        let (finish_teardown, release) = oneshot::channel();
        let active_host = host.clone();
        host.supervise_preview(Box::pin(async move {
            launch.await.unwrap();
            active_host.supervise_preview(Box::pin(async move {
                teardown_started.send(()).unwrap();
                release.await.unwrap();
                Ok(())
            }));
            Ok(())
        }));
        let drain = host.drain();
        tokio::pin!(drain);
        assert_eq!(futures_util::poll!(&mut drain), Poll::Pending);
        finish_launch.send(()).unwrap();
        teardown.await.unwrap();
        assert_eq!(futures_util::poll!(&mut drain), Poll::Pending);
        finish_teardown.send(()).unwrap();
        drain.await;
    }
}
