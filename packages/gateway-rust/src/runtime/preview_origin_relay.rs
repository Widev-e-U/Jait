//! Private per-browser transport. A socket serves either a single local origin
//! or a public-only SOCKS5 proxy, selected by the trusted launcher at startup.
#[path = "public_browser_relay.rs"]
mod public;
pub(crate) use public::public_browser_url;
#[path = "preview_origin_http.rs"]
mod http;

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
    net::{TcpStream, UnixListener},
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

enum Transport {
    Local(http::Origin),
    Public,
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
/// The browser mount must keep control endpoints separate and restrict which
/// processes can use the socket.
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
        let origin = http::Origin::new(url, destination)?;
        Self::bind(state_dir, Transport::Local(origin), authority).await
    }

    pub(crate) async fn start_public(
        state_dir: &Path,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) -> io::Result<Self> {
        Self::bind(state_dir, Transport::Public, authority).await
    }

    async fn bind(
        state_dir: &Path,
        transport: Transport,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) -> io::Result<Self> {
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
            serve(listener, &transport, authority.as_ref()).await;
        });
        Ok(Self { socket_path, task })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Wait for automatic closure, including loss of origin authority.
    pub(super) async fn closed(&mut self) {
        let _ = (&mut self.task).await;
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
    transport: &Transport,
    authority: &dyn PreviewBrowserAuthority,
) {
    // Browsers pool connections per origin. Public pages may use several
    // origins at once, while a project browser has a single approved peer.
    let limit = match transport {
        Transport::Local(_) => CONNECTION_LIMIT,
        Transport::Public => 48,
    };
    let mut connections = FuturesUnordered::new();
    let revoked = wait_for_revocation(authority);
    tokio::pin!(revoked);
    loop {
        tokio::select! {
            biased;
            () = &mut revoked => break,
            _ = connections.next(), if !connections.is_empty() => {},
            accepted = listener.accept(), if connections.len() < limit => {
                let Ok((stream, _)) = accepted else { break };
                connections.push(async move {
                    match transport {
                        Transport::Local(origin) => origin.serve(stream, authority).await,
                        Transport::Public => public::serve(stream, authority).await,
                    }
                });
            }
        }
    }
}

async fn connect_origin(
    destination: SocketAddr,
    authority: &dyn PreviewBrowserAuthority,
) -> Option<TcpStream> {
    if !is_authorized(authority).await {
        return None;
    }
    let origin = timeout(CONNECT_DEADLINE, TcpStream::connect(destination))
        .await
        .ok()?
        .ok()?;
    is_authorized(authority).await.then_some(origin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::core_io::HostError;
    use futures_util::future::BoxFuture;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, UnixStream},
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

    fn socket_test_dir() -> PathBuf {
        std::env::var_os("JAIT_PREVIEW_TEST_ARTIFACTS")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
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
    async fn public_relay_revocation_closes_socket_and_pending_connections() {
        let authority = Arc::new(Authority(AtomicBool::new(false)));
        let state = socket_test_dir();
        assert!(
            PreviewOriginRelay::start_public(&state, authority.clone())
                .await
                .is_err()
        );
        authority.0.store(true, Ordering::Release);
        let mut relay = PreviewOriginRelay::start_public(&state, authority.clone())
            .await
            .unwrap();
        let path = relay.socket_path().to_owned();
        let mut browser = UnixStream::connect(&path).await.unwrap();
        browser.write_all(&[5, 1, 0]).await.unwrap();
        let mut response = [0; 2];
        timeout(CONNECT_DEADLINE, browser.read_exact(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response, [5, 0]);
        authority.0.store(false, Ordering::Release);
        timeout(Duration::from_secs(3), relay.closed())
            .await
            .unwrap();
        assert!(!path.parent().unwrap().exists());
        assert_eq!(browser.read(&mut response).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn relay_requires_authority_and_the_exact_loopback_destination() {
        let (origin, addr, url) = fixture().await;
        let (other, other_addr, _) = fixture().await;
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let state = socket_test_dir();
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
        let request = format!(
            "POST /app?q=1 HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 7\r\nConnection: x-local-only\r\nX-Local-Only: remove\r\n\r\npreviewGET /next HTTP/1.1\r\nHost: {addr}\r\n\r\n"
        );
        browser.write_all(request.as_bytes()).await.unwrap();
        let (mut preview, _) = timeout(CONNECT_DEADLINE, origin.accept())
            .await
            .unwrap()
            .unwrap();
        let request = read_head(&mut preview).await.to_ascii_lowercase();
        assert!(
            request.starts_with("post /app?q=1 http/1.1\r\n"),
            "{request:?}"
        );
        assert!(
            request.contains(&format!("\r\nhost: {addr}\r\n")),
            "{request:?}"
        );
        assert!(!request.contains("x-local-only"));
        let mut payload = [0; 7];
        timeout(CONNECT_DEADLINE, preview.read_exact(&mut payload))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&payload, b"preview");
        assert!(
            timeout(Duration::from_millis(25), other.accept())
                .await
                .is_err()
        );
        preview.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: x-upstream-only\r\nX-Upstream-Only: remove\r\n\r\nready").await.unwrap();
        let mut response = Vec::new();
        timeout(CONNECT_DEADLINE, browser.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        let response = String::from_utf8(response).unwrap().to_ascii_lowercase();
        assert!(response.starts_with("http/1.1 200 ok\r\n"), "{response:?}");
        assert!(response.ends_with("\r\n\r\nready"), "{response:?}");
        assert!(!response.contains("x-upstream-only"));
        assert!(
            timeout(Duration::from_millis(25), origin.accept())
                .await
                .is_err()
        );
        relay.stop().await;
        assert!(!path.parent().unwrap().exists());
        assert!(UnixStream::connect(&path).await.is_err());
        assert_eq!(preview.read(&mut payload).await.unwrap(), 0);
    }

    async fn read_head(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> String {
        timeout(CONNECT_DEADLINE, async {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                assert!(head.len() < 8192);
                head.push(stream.read_u8().await.unwrap());
            }
            String::from_utf8(head).unwrap()
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn invalid_http_authority_and_upgrades_do_not_dial_the_origin() {
        let (origin, addr, url) = fixture().await;
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let relay = PreviewOriginRelay::start(
            &socket_test_dir(),
            &url,
            addr.port(),
            addr,
            authority.clone(),
        )
        .await
        .unwrap();
        for (request_line, headers) in [
            ("GET / HTTP/1.1".to_owned(), "".to_owned()),
            (
                "GET / HTTP/1.1".to_owned(),
                "Host: localhost:1\r\n".to_owned(),
            ),
            (
                "GET / HTTP/1.1".to_owned(),
                format!("Host: {addr}\r\nHost: {addr}\r\n"),
            ),
            (
                format!("GET http://{addr}/ HTTP/1.1"),
                format!("Host: {addr}\r\n"),
            ),
            (
                format!("CONNECT {addr} HTTP/1.1"),
                format!("Host: {addr}\r\n"),
            ),
            ("TRACE / HTTP/1.1".to_owned(), format!("Host: {addr}\r\n")),
            (
                "GET //localhost/ HTTP/1.1".to_owned(),
                format!("Host: {addr}\r\n"),
            ),
            (
                "GET / HTTP/1.1".to_owned(),
                format!("Host: {addr}\r\nConnection: upgrade\r\nUpgrade: other\r\n"),
            ),
            (
                "GET / HTTP/1.1".to_owned(),
                format!("Host: {addr}\r\nUpgrade: websocket\r\n"),
            ),
        ] {
            let mut browser = UnixStream::connect(relay.socket_path()).await.unwrap();
            browser
                .write_all(format!("{request_line}\r\n{headers}\r\n").as_bytes())
                .await
                .unwrap();
            assert!(
                read_head(&mut browser).await.starts_with("HTTP/1.1 400 "),
                "{request_line}"
            );
        }
        assert!(
            timeout(Duration::from_millis(25), origin.accept())
                .await
                .is_err()
        );
        let https = Url::parse(&format!("https://{addr}/")).unwrap();
        let result =
            PreviewOriginRelay::start(&socket_test_dir(), &https, addr.port(), addr, authority)
                .await;
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::Unsupported));
        relay.stop().await;
    }

    fn websocket_request(addr: SocketAddr) -> String {
        format!(
            "GET /hmr HTTP/1.1\r\nHost: {addr}\r\nConnection: Keep-Alive, Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: vite-hmr\r\n\r\n"
        )
    }

    #[tokio::test]
    async fn relay_never_switches_protocols_for_an_unexpected_or_invalid_response() {
        let (origin, addr, url) = fixture().await;
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let relay =
            PreviewOriginRelay::start(&socket_test_dir(), &url, addr.port(), addr, authority)
                .await
                .unwrap();
        let ordinary = format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        for (request, accept) in [
            (ordinary, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            (websocket_request(addr), "wrong-key"),
        ] {
            let mut browser = UnixStream::connect(relay.socket_path()).await.unwrap();
            browser.write_all(request.as_bytes()).await.unwrap();
            let (mut preview, _) = timeout(CONNECT_DEADLINE, origin.accept())
                .await
                .unwrap()
                .unwrap();
            read_head(&mut preview).await;
            preview.write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").as_bytes()).await.unwrap();
            let response = read_head(&mut browser).await;
            assert!(response.starts_with("HTTP/1.1 502 "), "{response:?}");
            assert_eq!(
                timeout(CONNECT_DEADLINE, preview.read(&mut [0]))
                    .await
                    .unwrap()
                    .unwrap(),
                0
            );
        }
        relay.stop().await;
    }

    #[tokio::test]
    async fn revoked_chat_closes_existing_streams_and_refuses_new_upstreams() {
        let (origin, addr, url) = fixture().await;
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let relay = PreviewOriginRelay::start(
            &socket_test_dir(),
            &url,
            addr.port(),
            addr,
            authority.clone(),
        )
        .await
        .unwrap();
        let path = relay.socket_path().to_path_buf();
        let mut browser = UnixStream::connect(&path).await.unwrap();
        let request = websocket_request(addr);
        browser.write_all(request.as_bytes()).await.unwrap();
        let (mut preview, _) = timeout(CONNECT_DEADLINE, origin.accept())
            .await
            .unwrap()
            .unwrap();
        let request = read_head(&mut preview).await.to_ascii_lowercase();
        assert!(request.starts_with("get /hmr http/1.1\r\n"), "{request:?}");
        assert!(
            request.contains("\r\nupgrade: websocket\r\n"),
            "{request:?}"
        );
        assert!(
            request.contains("\r\nsec-websocket-protocol: vite-hmr\r\n"),
            "{request:?}"
        );
        preview.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Protocol: vite-hmr\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n").await.unwrap();
        let response = read_head(&mut browser).await.to_ascii_lowercase();
        assert!(response.starts_with("http/1.1 101 "), "{response:?}");
        assert!(
            response.contains("\r\nconnection: upgrade\r\n"),
            "{response:?}"
        );
        // WebSocket ping and pong frames on the admitted HMR transport.
        let ping = [0x89, 0x80, 1, 2, 3, 4];
        browser.write_all(&ping).await.unwrap();
        let mut read_ping = [0; 6];
        timeout(CONNECT_DEADLINE, preview.read_exact(&mut read_ping))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read_ping, ping);
        preview.write_all(&[0x8a, 0]).await.unwrap();
        let mut pong = [0; 2];
        timeout(CONNECT_DEADLINE, browser.read_exact(&mut pong))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pong, [0x8a, 0]);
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
