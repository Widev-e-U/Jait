//! Unix socket transport for a single admitted local preview origin.
use crate::security::sandbox_manager::PreviewBrowserAuthority;
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::{
    fs, io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpStream, UnixListener, UnixStream},
    task::JoinHandle,
    time::{sleep, timeout},
};
use url::{Host, Url};

const CHECK_INTERVAL: Duration = Duration::from_secs(1);
const CHECK_DEADLINE: Duration = Duration::from_secs(1);
const CONNECT_DEADLINE: Duration = Duration::from_secs(2);
const CONNECTION_LIMIT: usize = 16;

pub(super) fn loopback_destinations(url: &Url, port: u16) -> Result<Vec<SocketAddr>, String> {
    let denied = || "Preview requires a loopback URL on the selected port".to_owned();
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(port)
    {
        return Err(denied());
    }
    Ok(match url.host() {
        Some(Host::Ipv4(ip)) if ip.is_loopback() => vec![SocketAddr::from((ip, port))],
        Some(Host::Ipv6(ip)) if ip.is_loopback() => vec![SocketAddr::from((ip, port))],
        Some(Host::Domain("localhost")) => vec![
            SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
        ],
        _ => return Err(denied()),
    })
}

struct RelaySocket {
    directory: PathBuf,
    path: PathBuf,
}

impl Drop for RelaySocket {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.directory);
    }
}

/// The caller binds the relay and its authority to the same admitted preview
/// generation. Only its origin socket may be mounted into the browser lease.
/// The relay transports bytes; the browser mount owns origin and control-plane
/// isolation, including which processes can use the socket.
pub struct PreviewOriginRelay {
    socket_path: PathBuf,
    task: JoinHandle<()>,
}

impl PreviewOriginRelay {
    /// `state_dir` is a gateway-owned directory, and `destination` is the
    /// specific socket selected by the trusted preview host for `url`.
    pub async fn start(
        state_dir: &Path,
        url: &Url,
        port: u16,
        destination: SocketAddr,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) -> io::Result<Self> {
        let permitted = loopback_destinations(url, port).map_err(io::Error::other)?;
        if port == 0 || !permitted.contains(&destination) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Preview relay requires the selected loopback origin",
            ));
        }
        if !is_authorized(authority.as_ref()).await {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Preview relay is no longer authorized",
            ));
        }

        let directory = state_dir
            .canonicalize()?
            .join(format!("p-{}", uuid::Uuid::new_v4().simple()));
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
        let socket = RelaySocket {
            path: directory.join("s"),
            directory,
        };
        let listener = UnixListener::bind(&socket.path)?;
        // A single socket bind mount can be used by a different container UID.
        // On the host, access remains scoped to the private parent directory.
        fs::set_permissions(&socket.path, fs::Permissions::from_mode(0o666))?;
        let socket_path = socket.path.clone();
        let task = tokio::spawn(async move {
            let _socket = socket;
            serve(listener, destination, authority.as_ref()).await;
        });
        Ok(Self { socket_path, task })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Await closure of the listener, all accepted streams and the socket path.
    pub async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}

impl Drop for PreviewOriginRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn is_authorized(authority: &dyn PreviewBrowserAuthority) -> bool {
    timeout(CHECK_DEADLINE, authority.authorize_start())
        .await
        .is_ok_and(|result| result.is_ok())
}

async fn wait_for_revocation(authority: &dyn PreviewBrowserAuthority) {
    loop {
        sleep(CHECK_INTERVAL).await;
        if !is_authorized(authority).await {
            return;
        }
    }
}

async fn serve(
    listener: UnixListener,
    destination: SocketAddr,
    authority: &dyn PreviewBrowserAuthority,
) {
    let mut connections = FuturesUnordered::new();
    let revoked = wait_for_revocation(authority);
    tokio::pin!(revoked);
    loop {
        tokio::select! {
            biased;
            () = &mut revoked => break,
            _ = connections.next(), if !connections.is_empty() => {},
            accepted = listener.accept(), if connections.len() < CONNECTION_LIMIT => {
                let Ok((stream, _)) = accepted else { break };
                connections.push(relay_stream(stream, destination, authority));
            }
        }
    }
}

async fn relay_stream(
    mut stream: UnixStream,
    destination: SocketAddr,
    authority: &dyn PreviewBrowserAuthority,
) {
    if !is_authorized(authority).await {
        return;
    }
    let Ok(Ok(mut origin)) = timeout(CONNECT_DEADLINE, TcpStream::connect(destination)).await
    else {
        return;
    };
    if is_authorized(authority).await {
        let _ = tokio::io::copy_bidirectional(&mut stream, &mut origin).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::core_io::HostError;
    use futures_util::future::BoxFuture;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    struct Authority(AtomicBool);

    impl PreviewBrowserAuthority for Authority {
        fn authorize_start(&self) -> BoxFuture<'_, Result<(), HostError>> {
            Box::pin(async {
                self.0
                    .load(Ordering::Acquire)
                    .then_some(())
                    .ok_or_else(|| HostError::Error("Preview chat is no longer authorized".into()))
            })
        }
    }

    async fn fixture() -> (TcpListener, SocketAddr, Url) {
        let origin = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = origin.local_addr().unwrap();
        (origin, addr, Url::parse(&format!("http://{addr}")).unwrap())
    }

    #[test]
    fn origin_selection_matches_preview_launch_policy() {
        let addresses = |url| loopback_destinations(&Url::parse(url).unwrap(), 4321);
        assert_eq!(addresses("http://localhost:4321/").unwrap().len(), 2);
        for url in ["http://127.0.0.1:4321/", "https://[::1]:4321/"] {
            assert_eq!(addresses(url).unwrap().len(), 1);
        }
        for url in [
            "http://127.0.0.1:4322/",
            "http://user:pass@127.0.0.1:4321/",
            "http://0.0.0.0:4321/",
            "http://[::ffff:127.0.0.1]:4321/",
            "http://localhost.example:4321/",
        ] {
            assert!(addresses(url).is_err(), "{url}");
        }
    }

    #[tokio::test]
    async fn relay_requires_authority_and_the_exact_loopback_destination() {
        let (origin, addr, url) = fixture().await;
        let (other, other_addr, _) = fixture().await;
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let state = std::env::temp_dir();
        assert!(
            PreviewOriginRelay::start(&state, &url, addr.port(), other_addr, authority.clone())
                .await
                .is_err()
        );
        authority.0.store(false, Ordering::Release);
        assert!(
            PreviewOriginRelay::start(&state, &url, addr.port(), addr, authority.clone())
                .await
                .is_err()
        );
        authority.0.store(true, Ordering::Release);
        let relay = PreviewOriginRelay::start(&state, &url, addr.port(), addr, authority)
            .await
            .unwrap();
        let path = relay.socket_path().to_path_buf();
        let mut browser = UnixStream::connect(&path).await.unwrap();
        let (mut preview, _) = timeout(CONNECT_DEADLINE, origin.accept())
            .await
            .unwrap()
            .unwrap();
        browser.write_all(b"preview").await.unwrap();
        let mut request = [0; 7];
        timeout(CONNECT_DEADLINE, preview.read_exact(&mut request))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&request, b"preview");
        assert!(
            timeout(Duration::from_millis(25), other.accept())
                .await
                .is_err()
        );
        preview.write_all(b"ready").await.unwrap();
        let mut response = [0; 5];
        timeout(CONNECT_DEADLINE, browser.read_exact(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&response, b"ready");
        relay.stop().await;
        assert!(!path.parent().unwrap().exists());
        assert!(UnixStream::connect(&path).await.is_err());
        assert_eq!(browser.read(&mut response).await.unwrap(), 0);
        assert_eq!(preview.read(&mut request).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn revoked_chat_closes_existing_streams_and_refuses_new_upstreams() {
        let (origin, addr, url) = fixture().await;
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let relay = PreviewOriginRelay::start(
            &std::env::temp_dir(),
            &url,
            addr.port(),
            addr,
            authority.clone(),
        )
        .await
        .unwrap();
        let path = relay.socket_path().to_path_buf();
        let mut browser = UnixStream::connect(&path).await.unwrap();
        let (mut preview, _) = timeout(CONNECT_DEADLINE, origin.accept())
            .await
            .unwrap()
            .unwrap();
        browser.write_all(b"a").await.unwrap();
        timeout(CONNECT_DEADLINE, preview.read_u8())
            .await
            .unwrap()
            .unwrap();
        authority.0.store(false, Ordering::Release);
        let mut byte = [0];
        if let Ok(mut late) = UnixStream::connect(&path).await {
            assert_eq!(
                timeout(CONNECT_DEADLINE, late.read(&mut byte))
                    .await
                    .unwrap()
                    .unwrap(),
                0
            );
        }
        let deadline = CHECK_INTERVAL + CHECK_DEADLINE + CONNECT_DEADLINE;
        assert_eq!(
            timeout(deadline, browser.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        assert_eq!(
            timeout(deadline, preview.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        assert!(!path.parent().unwrap().exists());
        assert!(
            timeout(Duration::from_millis(25), origin.accept())
                .await
                .is_err()
        );
    }
}
