//! Gateway-local Docker subprocesses and retained teardown for preview leases.
use super::command::{CommandSpec, run_command};
use crate::{
    security::sandbox_manager::{
        PreviewDockerHost, PreviewPipeControl, docker_socket_endpoint, is_full_container_id,
    },
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::{Semaphore, oneshot, watch},
    time::timeout,
};

const MAX_BUFFER: usize = 256 * 1024;
const MAX_COMMAND_MS: u64 = 30_000;
const CDP_TIMEOUT: Duration = Duration::from_millis(2_500);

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

    /// Start an already verified, lease-owned container over a non-TTY pipe.
    /// The caller retains container teardown ownership. Dropping the pipe
    /// closes its handles and the supervisor terminates and reaps the client.
    pub fn start_attached(&self, id: &str) -> Result<PreviewCdpPipe, HostError> {
        if !is_full_container_id(id) {
            return Err(HostError::Error(
                "Invalid preview Docker container ID".into(),
            ));
        }
        let mut child = Command::new(&self.executable)
            .env_clear()
            .current_dir(&self.workdir.0)
            .arg("--config")
            .arg(&self.workdir.0)
            .args([
                "--host",
                &self.endpoint,
                "start",
                "--attach",
                "--interactive",
                id,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| HostError::Error(format!("Preview Docker attached start: {error}")))?;
        let (lease, closed) = oneshot::channel();
        let io = PreviewCdpIo {
            input: child.stdin.take().expect("piped preview Docker stdin"),
            output: BufReader::new(child.stdout.take().expect("piped preview Docker stdout")),
            _lease: lease,
        };
        let workdir = self.workdir.clone();
        self.supervise_preview(Box::pin(async move {
            let _workdir = workdir;
            tokio::select! {
                result = child.wait() => result.map(|_| ()),
                _ = closed => child.kill().await,
            }
            .map_err(|error| HostError::Error(format!("Preview Docker attached client: {error}")))
        }));
        Ok(PreviewCdpPipe {
            io: Some(io),
            id: 0,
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

/// A single serialized connection to Chromium's private debugging pipe.
pub struct PreviewCdpPipe {
    io: Option<PreviewCdpIo>,
    id: u64,
}

struct PreviewCdpIo {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    _lease: oneshot::Sender<()>,
}

impl PreviewCdpPipe {
    pub async fn probe(&mut self) -> Result<(), HostError> {
        // A cancelled or failed request may have written a partial frame or
        // left a response unread. Close that pipe instead of reusing it.
        let mut io = self.io.take().ok_or_else(|| cdp_error("pipe is closed"))?;
        self.id += 1;
        let id = self.id;
        timeout(CDP_TIMEOUT, async {
            let mut request = json!({"id": id, "method": "Browser.getVersion"})
                .to_string()
                .into_bytes();
            request.push(0);
            io.input
                .write_all(&request)
                .await
                .map_err(|_| cdp_error("pipe write failed"))?;
            loop {
                let message = io.read_frame().await?;
                if message.get("id").is_none() && message["method"].is_string() {
                    continue;
                }
                if message["id"].as_u64() == Some(id)
                    && message.get("error").is_none()
                    && message["result"]["protocolVersion"]
                        .as_str()
                        .is_some_and(|version| !version.is_empty())
                {
                    return Ok(());
                }
                return Err(cdp_error("invalid browser version response"));
            }
        })
        .await
        .map_err(|_| cdp_error("request timed out"))??;
        self.io = Some(io);
        Ok(())
    }
}

impl PreviewCdpIo {
    async fn read_frame(&mut self) -> Result<Value, HostError> {
        let mut bytes = Vec::new();
        loop {
            let chunk = self
                .output
                .fill_buf()
                .await
                .map_err(|_| cdp_error("pipe read failed"))?;
            if chunk.is_empty() {
                return Err(cdp_error("pipe ended before a response"));
            }
            let end = chunk.iter().position(|byte| *byte == 0);
            let length = end.unwrap_or(chunk.len());
            if length > MAX_BUFFER - bytes.len() {
                return Err(cdp_error("frame exceeds the byte limit"));
            }
            bytes.extend_from_slice(&chunk[..length]);
            self.output.consume(length + usize::from(end.is_some()));
            if end.is_some() {
                return serde_json::from_slice(&bytes).map_err(|_| cdp_error("malformed frame"));
            }
        }
    }
}

fn cdp_error(message: &str) -> HostError {
    HostError::Error(format!("Preview CDP: {message}"))
}

fn path_error(error: std::io::Error) -> HostError {
    HostError::Error(format!("Preview Docker path: {error}"))
}

impl PreviewPipeControl for PreviewCdpPipe {
    fn probe(&mut self) -> BoxFuture<'_, Result<(), HostError>> {
        Box::pin(PreviewCdpPipe::probe(self))
    }
}

impl PreviewDockerHost for LocalPreviewDockerHost {
    fn start_preview_attached(&self, id: &str) -> Result<Box<dyn PreviewPipeControl>, HostError> {
        Ok(Box::new(self.start_attached(id)?))
    }

    fn run_docker(
        &self,
        args: Vec<String>,
        timeout_ms: u64,
    ) -> BoxFuture<'static, Result<String, HostError>> {
        let permitted = matches!(args.as_slice(), [flag, endpoint, verb, ..]
            if flag == "--host"
                && endpoint == &self.endpoint
                && (matches!(verb.as_str(), "create" | "inspect" | "rm")
                    || (verb == "start" && args.len() == 4 && is_full_container_id(&args[3]))));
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
    use std::{os::unix::fs::PermissionsExt, task::Poll};

    const SOCKET: &str = "/run/jait preview/docker.sock";
    const ENDPOINT: &str = "unix:///run/jait preview/docker.sock";
    const CONTAINER_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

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
                r#"#!/bin/bash
set -eu
[ "$1" = '--config' ]
[ "$2" = "$(pwd -P)" ]
[ ! -e config.json ]
[ "$3" = '--host' ]
[ "$4" = 'unix:///run/jait preview/docker.sock' ]
[ -z "${DOCKER_HOST+x}${DOCKER_CONTEXT+x}${DOCKER_CONFIG+x}${HOME+x}${HTTPS_PROXY+x}" ]
if [[ "$5" == start && "$#" == 8 ]]; then
    [[ "$6" == --attach && "$7" == --interactive ]]
    printf '%s' "$$" > child.pid
    /usr/bin/head -c 262145 /dev/zero >&2
    IFS= read -r -d '' request
    [[ "$request" == '{"id":1,"method":"Browser.getVersion"}' ]]
    case "$8" in
        a*)
            printf '%s\0%s' '{"method":"Target.targetCreated","params":{}}' '{"id":1,"res'
            /bin/sleep 0.02
            printf '%s\0' 'ult":{"protocolVersion":"1.3"}}'
            IFS= read -r -d '' request
            [[ "$request" == '{"id":2,"method":"Browser.getVersion"}' ]]
            printf '%s\0' '{"id":2,"result":{"protocolVersion":"1.3"}}'
            # Keep the fake attached client open until the lease closes stdin.
            if IFS= read -r -d '' request; then exit 69; fi
            ;;
        b*) /usr/bin/head -c 262145 /dev/zero | /usr/bin/tr '\000' 'x' ;;
        c*) printf '%s\0' '{"id":2,"result":{"protocolVersion":"1.3"}}' ;;
        d*) printf '%s' '{"id":1' ;;
        e*) exec /bin/sleep 30 ;;
        *) exit 70 ;;
    esac
    exit 0
fi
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
            host.run_docker(args("start", CONTAINER_ID), 50),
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
    async fn attached_start_uses_only_a_full_id_and_exchanges_framed_messages() {
        let fixture = Fixture::new();
        let host = fixture.host();
        for invalid in ["abc", "--attach", &"A".repeat(64), &"g".repeat(64)] {
            assert!(matches!(
                host.start_attached(invalid),
                Err(HostError::Error(_))
            ));
        }
        let bypass = [
            "--host",
            ENDPOINT,
            "start",
            "--attach",
            "--interactive",
            CONTAINER_ID,
        ];
        assert_eq!(
            host.run_docker(bypass.map(str::to_owned).into(), 2_000)
                .await,
            Err(HostError::Error("Invalid preview Docker command".into()))
        );
        let child_pid_path = host.workdir.0.join("child.pid");
        assert!(!child_pid_path.exists());
        let mut pipe = host.start_attached(CONTAINER_ID).unwrap();
        assert_eq!(pipe.probe().await, Ok(()));
        assert_eq!(pipe.probe().await, Ok(()));
        let drain = host.drain();
        tokio::pin!(drain);
        assert_eq!(futures_util::poll!(&mut drain), Poll::Pending);
        let pid = fs::read_to_string(child_pid_path).unwrap().parse().unwrap();
        drop(pipe);
        timeout(Duration::from_secs(2), drain).await.unwrap();
        // The supervisor has reaped the fake Docker client.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }

    #[tokio::test]
    async fn attached_pipe_fails_closed_on_oversize_mismatched_and_partial_frames() {
        let fixture = Fixture::new();
        let host = fixture.host();
        for (byte, error) in [
            ("b", "frame exceeds the byte limit"),
            ("c", "invalid browser version response"),
            ("d", "pipe ended before a response"),
        ] {
            let mut pipe = host.start_attached(&byte.repeat(64)).unwrap();
            assert_eq!(pipe.probe().await, Err(cdp_error(error)));
            assert_eq!(pipe.probe().await, Err(cdp_error("pipe is closed")));
        }
        timeout(Duration::from_secs(2), host.drain()).await.unwrap();
    }

    #[tokio::test]
    async fn attached_pipe_cancellation_or_timeout_closes_client_and_reaps_it() {
        let fixture = Fixture::new();
        let host = fixture.host();
        let id = "e".repeat(64);
        let mut pipe = host.start_attached(&id).unwrap();
        assert!(
            timeout(Duration::from_millis(100), pipe.probe())
                .await
                .is_err()
        );
        assert_eq!(pipe.probe().await, Err(cdp_error("pipe is closed")));
        timeout(Duration::from_secs(2), host.drain()).await.unwrap();
        let mut pipe = host.start_attached(&id).unwrap();
        assert_eq!(pipe.probe().await, Err(cdp_error("request timed out")));
        assert_eq!(pipe.probe().await, Err(cdp_error("pipe is closed")));
        timeout(Duration::from_secs(2), host.drain()).await.unwrap();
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
