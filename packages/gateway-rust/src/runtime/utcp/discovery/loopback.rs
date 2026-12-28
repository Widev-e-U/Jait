//! Bounded HTTP transport with validated addresses pinned for discovery and dispatch.
use super::{Discovery, MAX_BYTES, Review};
use reqwest::header::HeaderValue;
#[cfg(test)]
use serde_json::json;
use std::{net::SocketAddr, time::Duration};
#[cfg(test)]
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

// The URL comes from the reviewed plain template. Bind the complete answer
// set to that host and port before handing any socket to the HTTP client.
fn pinned(url: &url::Url, answers: &[SocketAddr]) -> Option<reqwest::ClientBuilder> {
    if answers.is_empty() || answers.len() > 32 {
        return None;
    }
    let port = url.port_or_known_default()?;
    let local = match url.host()? {
        url::Host::Domain(host) => super::super::local_hostname(host),
        url::Host::Ipv4(ip) if answers.iter().all(|a| a.ip() == ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) if answers.iter().all(|a| a.ip() == ip) => ip.is_loopback(),
        _ => return None,
    };
    let guard = crate::security::ssrf_guard::SsrfGuard::default();
    if !local {
        if url.scheme() != "https" {
            return None;
        }
        guard.validate(url.as_str()).ok()?;
    }
    for address in answers {
        if address.port() != port || address.ip().is_loopback() != local {
            return None;
        }
        if !local {
            if let std::net::IpAddr::V6(ip) = address.ip() {
                let [first, second, ..] = ip.segments();
                // Exclude non-global and protocol-assigned IPv6, including transition ranges.
                if first & 0xe000 != 0x2000
                    || (first == 0x2001 && second < 0x0200)
                    || first == 0x2002
                    || first == 0x3fff
                {
                    return None;
                }
            }
            guard.validate(&format!("https://{address}/")).ok()?;
        }
    }
    let builder = reqwest::Client::builder()
        .no_proxy()
        .retry(reqwest::retry::never());
    Some(match url.domain() {
        Some(host) => builder.resolve_to_addrs(host, answers),
        None => builder,
    })
}

#[test]
fn utcp_intake_complete_resolution() {
    let remote = url::Url::parse("https://public.example/manual").unwrap();
    let named = url::Url::parse("https://tools.localhost/manual").unwrap();
    let public = "8.8.8.8:443".parse().unwrap();
    let local = "[::1]:443".parse().unwrap();
    for url in [&remote, &named] {
        assert!(pinned(url, &[]).is_none());
        assert!(pinned(url, &[local, public]).is_none());
        assert!(pinned(url, &[public, local]).is_none());
    }
    for (url, address) in [(&remote, public), (&named, local)] {
        assert!(pinned(url, &[address; 32]).is_some());
        assert!(pinned(url, &[address; 33]).is_none());
        let mut wrong = address;
        wrong.set_port(444);
        assert!(pinned(url, &[address, wrong]).is_none());
    }
    assert!(pinned(&remote, &[public, "10.0.0.1:443".parse().unwrap()]).is_none());
    for address in [
        "[::ffff:127.0.0.1]:443",
        "[64:ff9b::7f00:1]:443",
        "[2002:7f00:1::]:443",
    ] {
        assert!(pinned(&remote, &[public, address.parse().unwrap()]).is_none());
    }
    assert!(
        pinned(
            &remote,
            &[public, "[2606:4700:4700::1111]:443".parse().unwrap()]
        )
        .is_some()
    );
    let literal = url::Url::parse("https://127.0.0.1/manual").unwrap();
    assert!(pinned(&literal, &[local]).is_none());
    let insecure = url::Url::parse("http://public.example:443/manual").unwrap();
    assert!(pinned(&insecure, &[public]).is_none());
}

#[derive(Clone, Copy)]
pub(in crate::runtime::utcp) enum Target {
    Local(SocketAddr),
    Public,
}

pub(in crate::runtime::utcp) struct Connection {
    client: reqwest::Client,
    origin: url::Origin,
}

impl Target {
    pub(in crate::runtime::utcp) async fn connect(self, url: &url::Url) -> Option<Connection> {
        let addresses = match self {
            Self::Local(target) if target.ip().is_loopback() && url.scheme() == "http" => {
                vec![target]
            }
            Self::Public if url.scheme() == "https" => {
                let host = url.host_str()?.trim_matches(['[', ']']);
                if super::super::local_hostname(host.trim_end_matches('.')) {
                    return None;
                }
                crate::security::ssrf_guard::SsrfGuard::default()
                    .validate(url.as_str())
                    .ok()?;
                tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio::net::lookup_host((host, url.port_or_known_default()?)),
                )
                .await
                .ok()?
                .ok()?
                .take(33)
                .collect()
            }
            _ => return None,
        };
        let client = pinned(url, &addresses)?
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(5))
            .build()
            .ok()?;
        Some(Connection {
            client,
            origin: url.origin(),
        })
    }
}

impl Connection {
    async fn get(
        &self,
        url: url::Url,
        auth_header: Option<(&str, HeaderValue)>,
    ) -> Option<Vec<u8>> {
        if url.origin() != self.origin
            || auth_header.is_some()
                && url.scheme() != "https"
                && url.host() != Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
        {
            return None;
        }
        let mut request = self.client.get(url);
        if let Some((name, mut value)) = auth_header {
            value.set_sensitive(true);
            request = request.header(name, value);
        }
        let mut response = request.send().await.ok()?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|n| n > MAX_BYTES as u64)
        {
            return None;
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > MAX_BYTES - body.len() {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        Some(body)
    }
}

impl Discovery<'_> {
    pub(in crate::runtime::utcp) async fn get(
        &self,
        connection: &Connection,
        url: url::Url,
        api_key: Option<&str>,
    ) -> Option<Vec<u8>> {
        let auth = match (self.vault_header.as_ref(), api_key) {
            (Some(header), Some(key)) => {
                let value = if header.prefix.is_empty() {
                    HeaderValue::from_str(key)
                } else {
                    HeaderValue::from_str(&format!("{}{key}", header.prefix))
                };
                Some((header.name, value.ok()?))
            }
            (None, None) => None,
            _ => return None,
        };
        connection.get(url, auth).await
    }

    #[cfg(test)]
    pub(in crate::runtime::utcp) async fn local_review(
        &mut self,
        owner: &str,
        target: SocketAddr,
        cancel: impl Future<Output = ()>,
    ) -> Review {
        let url = url::Url::parse(self.config["callTemplate"]["url"].as_str().unwrap()).unwrap();
        let Some(connection) = Target::Local(target).connect(&url).await else {
            return Review::Invalid;
        };
        self.tools(owner, &connection, None, cancel)
            .await
            .map_or_else(|review| review, |_| Review::DigestMatches)
    }

    pub(in crate::runtime::utcp) async fn tools(
        &mut self,
        owner: &str,
        connection: &Connection,
        api_key: Option<&str>,
        cancel: impl Future<Output = ()>,
    ) -> Result<Vec<serde_json::Value>, Review> {
        let attempt = self.begin(owner).ok_or(Review::Invalid)?;
        let url = url::Url::parse(self.config["callTemplate"]["url"].as_str().unwrap()).unwrap();
        let body = tokio::select! {
            biased;
            _ = cancel => None,
            result = self.get(connection, url, api_key) => result,
        };
        self.approved_tools(attempt, &body.unwrap_or_default())
    }
}

#[cfg(test)]
fn config(target: SocketAddr) -> serde_json::Value {
    json!({"ownerId":"owner","id":"fixture","vaultVariables":{},
        "callTemplate":{"name":"fixture","call_template_type":"http",
        "url":format!("http://localhost:{}/manual", target.port())}})
}

#[tokio::test]
async fn utcp_intake_local_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap();
    let config = config(target);
    let mut slot = Discovery::new(&config).unwrap();
    assert_eq!(
        slot.local_review("other", target, std::future::pending())
            .await,
        Review::Invalid
    );
    let mut wrong = target;
    wrong.set_port(0);
    assert_eq!(
        slot.local_review("owner", wrong, std::future::pending())
            .await,
        Review::Invalid
    );
    assert_eq!(
        slot.local_review("owner", target, std::future::ready(()))
            .await,
        Review::Invalid
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn utcp_intake_named_listener() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap();
    let mut row = config(target);
    let host = format!("tools.localhost:{}", target.port());
    row["callTemplate"]["url"] = json!(format!("http://{host}/manual"));
    let mut slot = Discovery::new(&row).unwrap();
    let server = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            assert!(request.len() < 8192);
            request.push(stream.read_u8().await.unwrap());
        }
        let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
        assert!(request.lines().any(|line| line == format!("host: {host}")));
        let body = json!({"tools":[{"name":"ping","inputs":{},"tool_call_template":{
            "call_template_type":"http","url":format!("http://{host}/ping")}}]})
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    };
    let review = slot.local_review("owner", target, std::future::pending());
    let (result, ()) = tokio::time::timeout(Duration::from_secs(7), async {
        tokio::join!(review, server)
    })
    .await
    .unwrap();
    assert_eq!(result, Review::NeedsReview);
}

#[tokio::test]
async fn utcp_intake_local_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap();
    let config = config(target);
    let mut slot = Discovery::new(&config).unwrap();
    let valid = json!({"tools":[{"name":"ping","inputs":{},"tool_call_template":{
        "call_template_type":"http","url":"https://example.org/ping"}}]})
    .to_string();
    for (status, body, expected) in [
        ("200 OK", valid.clone(), Review::NeedsReview),
        (
            "200 OK",
            serde_json::from_str::<serde_json::Value>(include_str!(
                "../../../../tests/fixtures/utcp-openapi.json"
            ))
            .unwrap()["document"]
                .to_string(),
            Review::NeedsReview,
        ),
        ("302 Found", valid.clone(), Review::Invalid),
        (
            "200 OK",
            format!("{valid}{}", " ".repeat(MAX_BYTES)),
            Review::Invalid,
        ),
    ] {
        let server = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 8192);
                request.push(stream.read_u8().await.unwrap());
            }
            assert!(request.starts_with(b"GET /manual HTTP/1.1\r\n"));
            let headers = format!(
                "HTTP/1.1 {status}\r\nLocation: http://{target}/redirect\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(headers.as_bytes()).await.unwrap();
            stream.write_all(body.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
        };
        let request = slot.local_review("owner", target, std::future::pending());
        let (actual, ()) = tokio::time::timeout(Duration::from_secs(7), async {
            tokio::join!(request, server)
        })
        .await
        .unwrap();
        assert_eq!(actual, expected);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
    }
}
