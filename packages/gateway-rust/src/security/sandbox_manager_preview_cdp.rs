//! Direct HTTP discovery for the loopback ports of a Docker preview lease.
use super::{Result, error};
use crate::security::sandbox_manager::BrowserProbe;
use serde::Deserialize;
use std::{num::NonZeroU16, sync::OnceLock, time::Duration};

pub(super) const QUERY_TIMEOUT: Duration = Duration::from_millis(2_500);
const TARGET_LIST_LIMIT: usize = 64 * 1024;

/// Constructed only from Docker-verified preview ports and fixed readiness paths.
#[derive(Clone, Copy)]
pub struct PreviewBrowserProbe {
    port: NonZeroU16,
    path: &'static str,
}

impl PreviewBrowserProbe {
    pub(super) fn novnc(port: NonZeroU16) -> Self {
        Self {
            port,
            path: "/vnc_lite.html",
        }
    }

    pub(super) fn cdp(port: NonZeroU16) -> Self {
        Self {
            port,
            path: "/json/version",
        }
    }

    pub fn url(&self) -> String {
        loopback_url(self.port, self.path)
    }

    pub(super) async fn ready(self, timeout_ms: u64) -> Result<bool> {
        let response = client()
            .get(self.url())
            .timeout(Duration::from_millis(timeout_ms))
            .send()
            .await
            .map_err(|_| error("Preview browser readiness request failed"))?;
        Ok(response.status().is_success())
    }
}

impl From<PreviewBrowserProbe> for BrowserProbe {
    fn from(probe: PreviewBrowserProbe) -> Self {
        Self::Http(probe.url())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewCdpTarget {
    port: NonZeroU16,
    container_id: String,
    id: String,
}

impl PreviewCdpTarget {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn websocket_url(&self) -> String {
        format!("ws://127.0.0.1:{}/devtools/page/{}", self.port, self.id)
    }

    pub(super) fn belongs_to(&self, port: NonZeroU16, container_id: &str) -> bool {
        self.port == port && self.container_id == container_id
    }

    pub(super) async fn current_url(&self) -> Result<Option<String>> {
        let page = load_page(self.port).await?;
        if page.id != self.id {
            return Err(error("Preview CDP page was replaced"));
        }
        Ok(page.url.filter(|url| can_publish_url(url)))
    }
}

#[derive(Deserialize)]
struct Target {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    url: Option<String>,
}

pub(super) async fn discover(port: NonZeroU16, container_id: &str) -> Result<PreviewCdpTarget> {
    let page = load_page(port).await?;
    // Derive the socket destination without using any URLs in the response.
    Ok(PreviewCdpTarget {
        port,
        container_id: container_id.to_owned(),
        id: page.id,
    })
}

async fn load_page(port: NonZeroU16) -> Result<Target> {
    let request_failed = |_| error("Preview CDP target list request failed");
    let mut response = client()
        .get(loopback_url(port, "/json/list"))
        .timeout(QUERY_TIMEOUT)
        .send()
        .await
        .map_err(request_failed)?;
    if !response.status().is_success() {
        return Err(error("Preview CDP target list unavailable"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(request_failed)? {
        if chunk.len() > TARGET_LIST_LIMIT - body.len() {
            return Err(error("Preview CDP target list exceeds the byte limit"));
        }
        body.extend_from_slice(&chunk);
    }
    let targets: Vec<Target> =
        serde_json::from_slice(&body).map_err(|_| error("Malformed preview CDP target list"))?;
    let mut pages = targets.into_iter().filter(|target| target.kind == "page");
    let page = pages
        .next()
        .ok_or_else(|| error("Preview CDP page unavailable"))?;
    if pages.next().is_some() {
        return Err(error("Ambiguous preview CDP page"));
    }
    if page.id.is_empty()
        || page.id.len() > 128
        || !page
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(error("Invalid preview CDP page ID"));
    }
    Ok(page)
}

pub(super) fn can_publish_url(raw: &str) -> bool {
    if raw == "about:blank" {
        return true;
    }
    !raw.chars().any(char::is_control)
        && reqwest::Url::parse(raw).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

fn loopback_url(port: NonZeroU16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .build()
            .expect("preview loopback discovery client")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
        task::JoinHandle,
    };

    async fn serve(path: &'static str, response: String) -> (NonZeroU16, JoinHandle<()>) {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let port = NonZeroU16::new(listener.local_addr().unwrap().port()).unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            socket.read_line(&mut line).await.unwrap();
            assert_eq!(line, format!("GET {path} HTTP/1.1\r\n"));
            loop {
                line.clear();
                assert_ne!(socket.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            socket
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        });
        (port, server)
    }

    async fn discovery_response(body: &str) -> (NonZeroU16, JoinHandle<()>) {
        serve(
            "/json/list",
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            ),
        )
        .await
    }

    #[tokio::test]
    async fn discovery_derives_the_socket_from_the_lease_and_page_id() {
        let (port, server) = discovery_response(
            r#"[{"type":"worker","id":"OTHER"},{"type":"page","id":"CDP123","webSocketDebuggerUrl":"ws://127.0.0.1:1/unrelated"}]"#,
        ).await;
        let target = discover(port, "leased-container").await.unwrap();
        assert_eq!(target.id(), "CDP123");
        assert!(target.belongs_to(port, "leased-container"));
        assert!(!target.belongs_to(port, "previous-container"));
        assert_eq!(
            target.websocket_url(),
            format!("ws://127.0.0.1:{port}/devtools/page/CDP123")
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn discovery_rejects_multiple_missing_malformed_or_unsafe_pages() {
        for (body, expected) in [
            (
                r#"[{"type":"page","id":"one"},{"type":"page","id":"two"}]"#,
                "Ambiguous preview CDP page",
            ),
            (
                r#"[{"type":"worker","id":"other"}]"#,
                "Preview CDP page unavailable",
            ),
            (
                r#"{"type":"page","id":"one"}"#,
                "Malformed preview CDP target list",
            ),
            (
                r#"[{"type":"page","id":"%2F.."}]"#,
                "Invalid preview CDP page ID",
            ),
        ] {
            let (port, server) = discovery_response(body).await;
            assert!(
                matches!(discover(port, "leased-container").await, Err(crate::tools::core_io::HostError::Error(detail)) if detail == expected)
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn discovery_and_readiness_do_not_follow_redirects() {
        let response =
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n";
        let (port, server) = serve("/json/list", response.into()).await;
        assert!(
            matches!(discover(port, "leased-container").await, Err(crate::tools::core_io::HostError::Error(detail)) if detail == "Preview CDP target list unavailable")
        );
        server.await.unwrap();
        let (port, server) = serve("/json/version", response.into()).await;
        assert!(!PreviewBrowserProbe::cdp(port).ready(1_000).await.unwrap());
        server.await.unwrap();
    }

    #[test]
    fn page_urls_exclude_credentials_and_browser_internal_content() {
        for published in [
            "about:blank",
            "http://localhost:3000/page",
            "https://jait.test/",
        ] {
            assert!(can_publish_url(published), "{published}");
        }
        for hidden in [
            "https://user:secret@jait.test/",
            "file:///private/project/index.html",
            "data:text/html,private-content",
            "chrome://settings/",
            "https://jait.test/\nother",
            "missing-scheme",
        ] {
            assert!(!can_publish_url(hidden), "{hidden}");
        }
    }

    #[tokio::test]
    async fn discovery_caps_the_streamed_target_list() {
        let body = " ".repeat(TARGET_LIST_LIMIT + 1);
        let (port, server) = serve(
            "/json/list",
            format!(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:X}\r\n{body}\r\n0\r\n\r\n",
                body.len(),
            ),
        )
        .await;
        assert!(
            matches!(discover(port, "leased-container").await, Err(crate::tools::core_io::HostError::Error(detail)) if detail == "Preview CDP target list exceeds the byte limit")
        );
        server.await.unwrap();
    }
}
