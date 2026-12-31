//! Linux public browser packaged alongside the gateway executable.
use super::preview_docker::{PreviewCdpPipe, PreviewSupervisor};
use crate::{
    security::sandbox_manager::{IsolatedPreviewBrowser, PreviewBrowserAuthority},
    tools::core_io::HostError,
};
use std::{
    fs::{self, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt, DuplexStream},
    net::UnixStream,
    process::{Child, Command},
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    time::timeout,
};
use url::Url;

type Result<T> = std::result::Result<T, HostError>;

const SANDBOX: &str = "/usr/bin/bwrap";
const PYTHON: &str = "/usr/bin/python3";

pub(super) struct NativePreviewHost {
    bundle: PathBuf,
    state_dir: PathBuf,
    sessions: Arc<Semaphore>,
    viewers: Arc<Semaphore>,
    pub(super) supervisor: PreviewSupervisor,
}

impl NativePreviewHost {
    pub(super) fn discover(state_dir: &Path) -> Option<Self> {
        let bundle = std::env::current_exe().ok()?.parent()?.join("obscura");
        bundle.is_dir().then(|| Self {
            bundle,
            state_dir: state_dir.to_owned(),
            sessions: Arc::new(Semaphore::new(4)),
            viewers: Arc::new(Semaphore::new(16)),
            supervisor: PreviewSupervisor::default(),
        })
    }

    pub(super) async fn start(
        &self,
        authority: Arc<dyn PreviewBrowserAuthority>,
        relay: &Path,
        origin: &Url,
    ) -> Result<IsolatedPreviewBrowser> {
        authority.authorize_start().await?;
        let permit = self
            .sessions
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("browser capacity reached"))?;
        let work = self
            .state_dir
            .join(format!("public-browser-{}", uuid::Uuid::new_v4().simple()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&work)
            .map_err(error)?;
        let work = Workdir(work);
        let mut child = sandbox_command(&self.bundle, relay, &work.0)
            .spawn()
            .map_err(error)?;
        let (control, _) = PreviewCdpPipe::attach(&mut child);
        let process = NativeBrowserProcess {
            child,
            work,
            _permit: permit,
            viewers: self.viewers.clone(),
        };
        IsolatedPreviewBrowser::start_native(authority, Box::new(control), origin, process).await
    }
}

fn sandbox_command(bundle: &Path, relay: &Path, work: &Path) -> Command {
    let mut command = Command::new(SANDBOX);
    command
        .env_clear()
        .args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--size",
            "134217728",
            "--tmpfs",
            "/tmp",
            "--setenv",
            "HOME",
            "/tmp",
            "--setenv",
            "LANG",
            "C.UTF-8",
            "--ro-bind",
            "/usr/lib",
            "/usr/lib",
            "--ro-bind",
            "/lib",
            "/lib",
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            "--ro-bind",
            PYTHON,
            PYTHON,
            "--ro-bind-try",
            "/usr/share/fonts/truetype",
            "/usr/share/fonts/truetype",
            "--ro-bind",
            "/etc/ssl/certs",
            "/etc/ssl/certs",
        ])
        .arg("--ro-bind")
        .arg(bundle)
        .arg("/opt/jait")
        .arg("--ro-bind")
        .arg(relay)
        .arg("/run/jait-preview-origin.sock")
        .arg("--bind")
        .arg(work)
        .arg("/tmp/jait-preview-control")
        .args([
            "--chdir",
            "/opt/jait",
            "--",
            PYTHON,
            "-I",
            "-S",
            "-B",
            "/opt/jait/native.py",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

struct Workdir(PathBuf);

impl Drop for Workdir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct NativeBrowserProcess {
    child: Child,
    work: Workdir,
    _permit: OwnedSemaphorePermit,
    viewers: Arc<Semaphore>,
}

impl NativeBrowserProcess {
    pub(crate) fn rfb(&self) -> NativeRfb {
        NativeRfb {
            socket: self.work.0.join("rfb.sock"),
            viewers: self.viewers.clone(),
        }
    }

    pub(crate) async fn stop(mut self) -> Result<()> {
        self.child.kill().await.map_err(error)
    }
}

#[derive(Clone)]
pub(crate) struct NativeRfb {
    socket: PathBuf,
    viewers: Arc<Semaphore>,
}

impl NativeRfb {
    pub(crate) async fn open(self, mut lifetime: watch::Receiver<()>) -> Result<DuplexStream> {
        let permit = self
            .viewers
            .try_acquire_owned()
            .map_err(|_| error("viewer capacity reached"))?;
        // The socket lives in the sandbox's only writable host directory.
        // Pin the socket inode without following a sandbox-created symlink.
        let socket = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(self.socket)
            .map_err(error)?;
        if !socket.metadata().map_err(error)?.file_type().is_socket() {
            return Err(error("invalid viewer socket"));
        }
        let connect = async {
            let path = format!("/proc/self/fd/{}", socket.as_raw_fd());
            let mut socket = UnixStream::connect(path).await.map_err(error)?;
            let mut greeting = [0; 12];
            socket.read_exact(&mut greeting).await.map_err(error)?;
            if &greeting != b"RFB 003.008\n" {
                return Err(error("invalid viewer greeting"));
            }
            Ok((socket, greeting))
        };
        let (mut socket, greeting) = tokio::select! {
            biased;
            _ = lifetime.changed() => return Err(error("browser closed")),
            result = timeout(Duration::from_secs(3), connect) => result.map_err(error)??,
        };
        let (client, mut bridge) = io::duplex(32 * 1024);
        bridge.write_all(&greeting).await.map_err(error)?;
        tokio::spawn(async move {
            let _permit = permit;
            tokio::select! {
                _ = lifetime.changed() => {},
                _ = io::copy_bidirectional(&mut bridge, &mut socket) => {},
            }
        });
        Ok(client)
    }
}

fn error(message: impl std::fmt::Display) -> HostError {
    HostError::Error(format!("Bundled browser: {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::future::BoxFuture;
    use tokio::net::UnixListener;

    struct FixtureAuthority;

    impl PreviewBrowserAuthority for FixtureAuthority {
        fn authorize_start(&self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn authorize_capture(&self) -> BoxFuture<'_, Result<()>> {
            self.authorize_start()
        }
    }

    async fn serve_fixture(mut stream: UnixStream) -> io::Result<()> {
        let mut greeting = [0; 3];
        stream.read_exact(&mut greeting).await?;
        assert_eq!(greeting, [5, 1, 0]);
        stream.write_all(&[5, 0]).await?;
        let mut request = [0; 5];
        stream.read_exact(&mut request).await?;
        assert_eq!(&request[..4], &[5, 1, 0, 3]);
        let mut target = vec![0; usize::from(request[4]) + 2];
        stream.read_exact(&mut target).await?;
        assert_eq!(&target, b"obscura.fixture.invalid\0P");
        stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") && headers.len() < 8192 {
            headers.push(stream.read_u8().await?);
        }
        let html = br#"<!doctype html><title>Bundled Obscura</title><body style="background:#eff6ff"><h1>Bundled Obscura</h1><p>This page was rendered in Jait's native browser sandbox.</p></body>"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            html.len()
        );
        stream.write_all(response.as_bytes()).await?;
        stream.write_all(html).await?;
        stream.shutdown().await
    }

    #[tokio::test]
    #[ignore = "requires a staged Linux Obscura bundle and bubblewrap"]
    async fn bundled_obscura_renders_without_docker() {
        let bundle = PathBuf::from(
            std::env::var_os("JAIT_TEST_OBSCURA_BUNDLE").expect("absolute staged Obscura bundle"),
        );
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let base = repo.join(".jait/artifacts/disposable");
        fs::create_dir_all(&base).unwrap();
        let state = base.join(format!(
            "obscura-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ));
        fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
        let state = Workdir(state);
        let relay = state.0.join("relay");
        let socket = UnixListener::bind(&relay).unwrap();
        // This fixture never resolves or connects to a target. It serves only
        // synthetic content over the bound socket.
        let fixture = tokio::spawn(async move {
            while let Ok((stream, _)) = socket.accept().await {
                tokio::spawn(serve_fixture(stream));
            }
        });
        let host = NativePreviewHost {
            bundle,
            state_dir: state.0.clone(),
            sessions: Arc::new(Semaphore::new(1)),
            viewers: Arc::new(Semaphore::new(1)),
            supervisor: PreviewSupervisor::default(),
        };
        let url = Url::parse("http://obscura.fixture.invalid/").unwrap();
        let mut browser = host
            .start(Arc::new(FixtureAuthority), &relay, &url)
            .await
            .unwrap();
        assert_eq!(browser.take_initial_page().unwrap().url, url.as_str());
        let access = browser.rfb_access();
        let mut viewer = access.open().await.unwrap();
        let mut greeting = [0; 12];
        viewer.read_exact(&mut greeting).await.unwrap();
        assert_eq!(&greeting, b"RFB 003.008\n");
        assert!(browser.screenshot(&url.origin()).await.unwrap().is_some());
        browser.stop().await.unwrap();
        assert!(access.open().await.is_err());
        assert_eq!(host.sessions.available_permits(), 1);
        fixture.abort();
    }
}
