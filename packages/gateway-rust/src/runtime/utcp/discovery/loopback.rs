//! Test fixture only. The caller supplies the listener, never a network permission.
use super::{Discovery, MAX_BYTES, Review};
use serde_json::json;
use std::{net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

async fn fetch(url: url::Url, target: SocketAddr) -> Option<Vec<u8>> {
    if !target.ip().is_loopback()
        || url.scheme() != "http"
        || url.port_or_known_default() != Some(target.port())
    {
        return None;
    }
    let matches_target = match url.host()? {
        url::Host::Domain("localhost") => true,
        url::Host::Ipv4(ip) => target.ip() == ip,
        url::Host::Ipv6(ip) => target.ip() == ip,
        _ => false,
    };
    if !matches_target {
        return None;
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .resolve("localhost", target)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(5))
        .build()
        .ok()?;
    let mut response = client.get(url).send().await.ok()?;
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

impl Discovery<'_> {
    async fn local_review(
        &mut self,
        owner: &str,
        target: SocketAddr,
        cancel: impl Future<Output = ()>,
    ) -> Review {
        let Some(attempt) = self.begin(owner) else {
            return Review::Invalid;
        };
        let url = url::Url::parse(self.config["callTemplate"]["url"].as_str().unwrap()).unwrap();
        let body = tokio::select! {
            biased;
            _ = cancel => None,
            result = fetch(url, target) => result,
        };
        self.finish(attempt, &body.unwrap_or_default())
    }
}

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
