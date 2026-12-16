//! Adapt an operator-configured two-endpoint service to rmcp. The SDK
//! owns JSON-RPC, request IDs, initialization, cancellation and responses.
//! sse-stream owns event decoding. Never follow a peer to a different origin.
use super::{
    Config,
    wire::{LIMIT, endpoint},
};
use futures_util::{StreamExt, TryStreamExt, sink, stream};
use reqwest::{
    Url,
    header::{ACCEPT, CACHE_CONTROL, CONTENT_TYPE, HeaderMap},
};
use rmcp::{
    RoleClient,
    model::{ClientJsonRpcMessage, ServerJsonRpcMessage},
    transport::{Transport, sink_stream::SinkStreamTransport},
};
use sse_stream::SseByteStream;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

fn post_address(base: &Url, message: &str) -> Option<Url> {
    if message.is_empty() || message.len() > 8192 || message.chars().any(char::is_control) {
        return None;
    }
    let post = base.join(message).ok()?;
    (post.origin() == base.origin()
        && post.username().is_empty()
        && post.password().is_none()
        && post.fragment().is_none())
    .then_some(post)
}

pub(super) async fn transport(
    config: &Config,
    operator: bool,
) -> Option<impl Transport<RoleClient, Error = io::Error> + 'static> {
    let (client, url, headers) = endpoint(config, operator).await?;
    let headers: HeaderMap = headers.into_iter().collect();
    let response = client
        .get(url.clone())
        .headers(headers.clone())
        .header(ACCEPT, "text/event-stream")
        .header(CACHE_CONTROL, "no-cache")
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK
        || !response
            .headers()
            .get(CONTENT_TYPE)?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            .trim()
            .eq_ignore_ascii_case("text/event-stream")
    {
        return None;
    }
    // A peer may never finish a block. Bound bytes before the decoder can
    // accumulate them. Separately cap each complete event from a packed chunk.
    let budget = Arc::new(AtomicUsize::new(LIMIT));
    let remaining = budget.clone();
    let bytes = response
        .bytes_stream()
        .map_err(|_| io::Error::other("MCP event stream closed"))
        .map_ok(move |chunk| {
            remaining
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                    left.checked_sub(chunk.len())
                })
                .map(|_| chunk)
                .map_err(|_| io::Error::other("MCP event exceeded the limit"))
        })
        .and_then(std::future::ready);
    let mut events = Box::pin(SseByteStream::new(bytes).map(move |event| {
        budget.store(LIMIT, Ordering::Relaxed);
        event
    }));
    let post = loop {
        let event = events.next().await?.ok()?;
        if event.event.as_deref() == Some("endpoint") {
            break post_address(&url, event.data.as_deref()?)?;
        }
        if event.data.is_some() {
            return None;
        }
    };
    let messages = stream::unfold(events, |mut events| async move {
        loop {
            let event = events.next().await?.ok()?;
            if event.event.as_deref() == Some("endpoint") {
                return None;
            }
            if !matches!(event.event.as_deref(), None | Some("" | "message")) {
                continue;
            }
            let Some(data) = event.data.filter(|s| !s.is_empty()) else {
                continue;
            };
            if data.len() > LIMIT {
                return None;
            }
            let message = serde_json::from_str::<ServerJsonRpcMessage>(&data).ok()?;
            return Some((message, events));
        }
    });
    let requests = sink::unfold(
        (client, post, headers),
        |state, message: ClientJsonRpcMessage| async move {
            let (client, url, headers) = &state;
            let response = client
                .post(url.clone())
                .headers(headers.clone())
                .timeout(Duration::from_secs(30))
                .json(&message)
                .send()
                .await
                .map_err(|_| io::Error::other("MCP request failed"))?;
            if !response.status().is_success() {
                return Err(io::Error::other("MCP request rejected"));
            }
            Ok(state)
        },
    );
    Some(SinkStreamTransport::new(
        Box::pin(requests),
        Box::pin(messages),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_posts_cannot_redirect_gateway_credentials() {
        let base = Url::parse("https://example.test/mcp/sse").unwrap();
        assert_eq!(
            post_address(&base, "messages?session=1").unwrap().as_str(),
            "https://example.test/mcp/messages?session=1"
        );
        assert!(post_address(&base, "/messages").is_some());
        for url in [
            "",
            "//other.test/post",
            "http://example.test/",
            "https://example.test:9443/",
            "https://user@example.test/post",
            "/post#x",
            "/a\nb",
            "data:text/plain,x",
        ] {
            assert!(post_address(&base, url).is_none(), "{url}")
        }
    }
}
