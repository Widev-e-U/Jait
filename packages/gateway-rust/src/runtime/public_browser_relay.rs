//! SOCKS5 CONNECT for isolated public browsers. This relay has no TCP listener on the host.
//! Every new connection, including those for redirects and subresources, resolves
//! independently. Never give an unchecked host name to the connector.
use super::{PreviewBrowserAuthority, is_authorized};
use crate::security::ssrf_guard::SsrfGuard;
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional},
    net::{TcpStream, UnixStream, lookup_host},
    time::timeout,
};
use url::{Host, Url};

const HANDSHAKE: Duration = Duration::from_secs(5);
const OPEN: Duration = Duration::from_secs(10);
const MAX_ANSWERS: usize = 32;

fn web_port(port: u16) -> bool {
    matches!(port, 80 | 443)
}

// Match the pinned web transport's SSRF checks and reject transition networks,
// the deprecated anycast relay and the Azure platform address as well.
fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if matches!(v4.octets(), [192, 88, 99, _] | [168, 63, 129, 16]) {
                return false;
            }
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            if s[0] & 0xe000 != 0x2000
                || s[0] == 0x2002
                || (s[0] == 0x2001 && s[1] < 0x200)
                || s[0] == 0x3fff
            {
                return false;
            }
        }
    }
    let socket = SocketAddr::new(ip, 443);
    SsrfGuard::default()
        .validate(&format!("https://{socket}/"))
        .is_ok()
}

fn public_name(host: &str) -> bool {
    let name = host.strip_suffix('.').unwrap_or(host);
    name.len() <= 253
        && name.contains('.')
        && ![".localhost", ".local", ".internal", ".home.arpa", ".onion"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        && name != "home.arpa"
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn public_host<T: AsRef<str>>(host: &Host<T>) -> bool {
    match host {
        Host::Domain(name) => public_name(name.as_ref()),
        Host::Ipv4(ip) => public_ip((*ip).into()),
        Host::Ipv6(ip) => public_ip((*ip).into()),
    }
}

/// Syntax check for admission and launch. DNS policy is applied at connect time.
pub(crate) fn public_browser_url(raw: &str) -> Option<Url> {
    if raw.len() > 4096
        || raw
            .chars()
            .any(|c| c.is_control() || c == '\\' || c.is_whitespace())
    {
        return None;
    }
    let (scheme, tail) = raw.split_once("://")?;
    let authority = tail.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':') {
        return None;
    }
    let url = SsrfGuard::default().validate(raw).ok()?;
    (scheme.eq_ignore_ascii_case(url.scheme())
        && url.username().is_empty()
        && url.password().is_none()
        && web_port(url.port_or_known_default()?)
        && public_host(&url.host()?))
    .then_some(url)
}

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Public browser destination refused",
    )
}

async fn read_destination(stream: &mut UnixStream) -> io::Result<(Host<String>, u16)> {
    let mut header = [0; 4];
    stream.read_exact(&mut header).await?;
    if header[..3] != [5, 1, 0] {
        return Err(denied());
    }
    let host = match header[3] {
        1 => Host::Ipv4(Ipv4Addr::from(stream.read_u32().await?)),
        4 => Host::Ipv6(Ipv6Addr::from(stream.read_u128().await?)),
        3 => {
            let len = stream.read_u8().await?;
            let mut raw = vec![0; usize::from(len)];
            stream.read_exact(&mut raw).await?;
            if !raw.is_ascii() || raw.contains(&b'%') {
                return Err(denied());
            }
            Host::parse(std::str::from_utf8(&raw).map_err(|_| denied())?).map_err(|_| denied())?
        }
        _ => return Err(denied()),
    };
    let port = stream.read_u16().await?;
    if !web_port(port) || !public_host(&host) {
        return Err(denied());
    }
    Ok((host, port))
}

async fn accept(stream: &mut UnixStream) -> io::Result<()> {
    if stream.read_u8().await? != 5 {
        return Err(denied());
    }
    let count = stream.read_u8().await?;
    let mut methods = vec![0; usize::from(count)];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        stream.write_all(&[5, 0xff]).await?;
        return Err(denied());
    }
    stream.write_all(&[5, 0]).await
}

fn validated_answers(
    answers: impl Iterator<Item = SocketAddr>,
    port: u16,
) -> io::Result<Vec<SocketAddr>> {
    let answers: Vec<_> = answers.take(MAX_ANSWERS + 1).collect();
    if answers.is_empty()
        || answers.len() > MAX_ANSWERS
        || !web_port(port)
        || answers
            .iter()
            .any(|a| a.port() != port || !public_ip(a.ip()))
    {
        return Err(denied());
    }
    Ok(answers)
}

async fn open(
    stream: &mut UnixStream,
    authority: &dyn PreviewBrowserAuthority,
) -> io::Result<TcpStream> {
    let (host, port) = read_destination(stream).await?;
    if !is_authorized(authority).await {
        return Err(denied());
    }
    let peers = match host {
        Host::Domain(name) => {
            // Always resolve an absolute name. Never use a host search suffix.
            let absolute = format!("{}.", name.trim_end_matches('.'));
            validated_answers(lookup_host((absolute.as_str(), port)).await?, port)?
        }
        Host::Ipv4(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Ipv6(ip) => vec![SocketAddr::new(ip.into(), port)],
    };
    for peer in peers {
        if let Some(socket) = super::connect_origin(peer, authority).await {
            socket.set_nodelay(true)?;
            return Ok(socket);
        }
    }
    Err(denied())
}

pub(super) async fn serve(mut browser: UnixStream, authority: &dyn PreviewBrowserAuthority) {
    if !matches!(timeout(HANDSHAKE, accept(&mut browser)).await, Ok(Ok(()))) {
        return;
    }
    let socket = timeout(OPEN, open(&mut browser, authority))
        .await
        .ok()
        .and_then(Result::ok);
    tunnel(browser, socket).await;
}

async fn tunnel(mut browser: UnixStream, socket: Option<impl AsyncRead + AsyncWrite + Unpin>) {
    let status = if socket.is_some() { 0 } else { 2 };
    // Do not leak address information, DNS errors or details of the host.
    if browser
        .write_all(&[5, status, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .is_err()
    {
        return;
    }
    if let Some(mut socket) = socket {
        // The relay owns this future and drops both streams on revocation.
        let _ = copy_bidirectional(&mut browser, &mut socket).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::core_io::HostError;
    use futures_util::future::BoxFuture;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct NoDial(AtomicUsize);

    impl PreviewBrowserAuthority for NoDial {
        fn authorize_start(&self) -> BoxFuture<'_, Result<(), HostError>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(HostError::Error("unauthorized test connection".into())) })
        }
    }

    #[test]
    fn public_targets_require_safe_web_urls() {
        for raw in [
            "https://example.com/a?b=c#ok",
            "http://www.example.org:80/",
            "https://8.8.8.8",
            "https://[2606:4700:4700::1111]/",
        ] {
            assert!(public_browser_url(raw).is_some(), "{raw}");
        }
        for raw in [
            "https://localhost./",
            "https://x.localhost",
            "http://127.1",
            "http://0x7f000001",
            "http://10.1.1.1",
            "http://192.168.1.2",
            "https://169.254.169.254",
            "https://168.63.129.16",
            "http://192.88.99.1",
            "http://100.64.1.1",
            "https://[::1]",
            "https://[fe80::a]",
            "http://[::ffff:8.8.8.8]",
            "https://[2002:7f00:1::]",
            "https://[64:ff9b::a00:1]",
            "https://[fc00::1]",
            "https://[2001:db8::1]",
            "file:///etc/hosts",
            "ftp://example.com",
            "https://@example.org/",
            "http://user:pass@example.org",
            "https://example.com:8080",
            "http://example.com:0",
            "http://example.com:/",
            "https:example.org",
            "http:///example.com",
            "https://a.internal",
            "https://router",
            "https://a..b",
            "https://test\n.example.org",
        ] {
            assert!(public_browser_url(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn dns_must_return_only_public_peers_on_the_requested_port() {
        let safe: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let forbidden: SocketAddr = "[::ffff:127.0.0.1]:443".parse().unwrap();
        assert_eq!(validated_answers([safe].into_iter(), 443).unwrap(), [safe]);
        assert!(validated_answers([safe, forbidden].into_iter(), 443).is_err());
        assert!(validated_answers([safe].into_iter(), 80).is_err());
        assert!(validated_answers(std::iter::empty(), 443).is_err());
        assert!(validated_answers(std::iter::repeat(safe), 443).is_err());
    }

    #[tokio::test]
    async fn tunnel_preserves_bytes_and_supports_half_close() {
        let (mut client, relay) = UnixStream::pair().unwrap();
        let (outbound, mut server) = UnixStream::pair().unwrap();
        timeout(Duration::from_secs(2), async {
            tokio::join!(tunnel(relay, Some(outbound)), async {
                let mut reply = [0; 10];
                client.read_exact(&mut reply).await.unwrap();
                assert_eq!(reply, [5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
                client.write_all(&[0x16, 3, 1, 0, 255]).await.unwrap();
                client.shutdown().await.unwrap();
                let mut bytes = vec![];
                server.read_to_end(&mut bytes).await.unwrap();
                assert_eq!(bytes, [0x16, 3, 1, 0, 255]);
                server.write_all(b"response").await.unwrap();
                server.shutdown().await.unwrap();
                bytes.clear();
                client.read_to_end(&mut bytes).await.unwrap();
                assert_eq!(bytes, b"response");
            });
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn handshake_supports_browser_dns_without_resolving_during_parse() {
        let (mut client, mut relay) = UnixStream::pair().unwrap();
        client
            .write_all(b"\x05\x01\x00\x05\x01\x00\x03\x0bexample.com\x01\xbb")
            .await
            .unwrap();
        accept(&mut relay).await.unwrap();
        let mut reply = [0; 2];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, [5, 0]);
        assert_eq!(
            read_destination(&mut relay).await.unwrap(),
            (Host::Domain("example.com".to_owned()), 443)
        );
    }

    #[tokio::test]
    async fn invalid_socks_requests_and_revoked_grants_do_not_reach_dns() {
        for (request, checks) in [
            (&b"\x05\x01\x00\x01\x7f\x00\x00\x01\x00\x50"[..], 0),
            (b"\x05\x01\x00\x03\x09localhost\x01\xbb", 0),
            (b"\x05\x01\x00\x03\x09foo@a.com\x01\xbb", 0),
            (b"\x05\x01\x00\x01\x08\x08\x08\x08\x00\x16", 0),
            (b"\x05\x03\x00\x01", 0),
            (b"\x05\x01\x00\x03\x0bexample.com\x01\xbb", 1),
        ] {
            let authority = NoDial(AtomicUsize::new(0));
            let (mut client, relay) = UnixStream::pair().unwrap();
            client.write_all(&[5, 1, 0]).await.unwrap();
            client.write_all(request).await.unwrap();
            client.shutdown().await.unwrap();
            serve(relay, &authority).await;
            let mut replies = [0; 12];
            client.read_exact(&mut replies).await.unwrap();
            assert_eq!(replies[..4], [5, 0, 5, 2]);
            assert_eq!(authority.0.load(Ordering::SeqCst), checks);
        }
    }
}
