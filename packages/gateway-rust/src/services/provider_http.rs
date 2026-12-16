//! HTTP primitives for authenticated mail and calendar providers. Callers
//! validate the provider endpoint before creating a request.
use std::time::Duration;

pub(super) fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(4)
        .build()
        .map_err(|_| "Cannot initialize provider HTTP client".to_owned())
}

pub(super) enum ReadError {
    TooLarge,
    Read,
}
pub(super) async fn bounded(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ReadError> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(ReadError::TooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ReadError::Read)? {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(ReadError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) fn loopback_base(raw_base: &str, setting: &str) -> Result<String, String> {
    let base = raw_base.trim().trim_end_matches('/').to_owned();
    let parsed = url::Url::parse(&base).map_err(|_| "Invalid local provider API base")?;
    if parsed.scheme() != "http"
        || !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(format!(
            "{setting} must be a loopback http:// URL for local testing"
        ));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}
