//! Client connections use only validated DNS answers. The shared web tool
//! follows redirects itself, passing each hop back through this policy.
use super::safe_endpoint;
use crate::{
    security::ssrf_guard::SsrfGuard,
    tools::browser_tools::{HttpPort, HttpRequest, HttpResponse, drain},
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use url::Url;

const BLOCKED: &str = "The public web destination could not be approved.";
fn permitted(address: &SocketAddr) -> bool {
    if let IpAddr::V6(v6) = address.ip() {
        let s = v6.segments();
        if v6.to_ipv4_mapped().is_some()
            || s[0] & 0xe000 != 0x2000
            || s[0] == 0x2002
            || (s[0] == 0x2001 && s[1] < 0x200)
            || s[0] == 0x3fff
        {
            return false;
        }
    }
    SsrfGuard::default()
        .validate(&format!("https://{address}/"))
        .is_ok()
}
fn target(original: &Url, req: &HttpRequest, search: bool) -> Option<Url> {
    let target = safe_endpoint(&req.url)?;
    if req.ignore_tls_errors
        || target.origin() != original.origin()
        || (search && target.scheme() != "https")
    {
        return None;
    }
    if !search
        && original != &target
        && (req.body.is_some() || !matches!(req.method.as_str(), "GET" | "HEAD"))
    {
        return None;
    }
    Some(target)
}
pub(super) fn pinned(original: Url, search: bool) -> HttpPort {
    Arc::new(move |req| {
        let original = original.clone();
        Box::pin(async move {
            let deadline = Duration::from_millis(req.timeout_ms.clamp(1, 60_000));
            tokio::time::timeout(deadline, send(&original, req, search, deadline))
                .await
                .map_err(|_| "Web request timed out.".to_owned())?
        })
    })
}
async fn send(
    original: &Url,
    req: HttpRequest,
    search: bool,
    timeout: Duration,
) -> Result<HttpResponse, String> {
    let url = target(original, &req, search).ok_or(BLOCKED)?;
    let host = url.host_str().ok_or(BLOCKED)?.trim_matches(['[', ']']);
    let port = url
        .port_or_known_default()
        .filter(|n| *n != 0)
        .ok_or(BLOCKED)?;
    let answers = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| BLOCKED)?
        .take(33)
        .collect::<Vec<_>>();
    if answers.is_empty() || answers.len() > 32 || !answers.iter().all(permitted) {
        return Err(BLOCKED.into());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &answers)
        .connect_timeout(Duration::from_secs(4))
        .timeout(timeout)
        .build()
        .map_err(|_| BLOCKED)?;
    let method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|_| BLOCKED)?;
    let mut request = client.request(method, url.clone());
    for (name, value) in &req.headers {
        request = request.header(name, value);
    }
    if let Some(body) = req.body {
        request = request.body(body);
    }
    let response = request.send().await.map_err(|_| "Web connection failed.")?;
    if search && !response.status().is_success() {
        return Err(format!(
            "Search returned HTTP {}.",
            response.status().as_u16()
        ));
    }
    let mut response = drain(response, req.max_bytes)
        .await
        .map_err(|_| "Unable to read web response.")?;
    if let Some(location) = &response.location {
        // Validate before the shared presentation layer can retain a Location
        // containing credentials, and before any redirected connection.
        let next = url.join(location).map_err(|_| BLOCKED)?;
        if safe_endpoint(next.as_str()).is_none() || next.origin() != original.origin() {
            return Err(BLOCKED.into());
        }
        response.location = Some(next.into());
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_tools_web_transport_rejects_mixed_dns_and_retargeted_requests() {
        let public: SocketAddr = "1.1.1.1:443".parse().unwrap();
        assert!(permitted(&public));
        for raw in [
            "127.0.0.1:80",
            "169.254.169.254:80",
            "192.168.0.8:443",
            "[::1]:80",
            "[::ffff:127.0.0.1]:443",
            "[64:ff9b::a00:1]:443",
            "[fe80::a]:80",
            "[2001:db8::1]:80",
        ] {
            let addr = raw.parse().unwrap();
            assert!(![public, addr].iter().all(permitted));
        }
        let base = Url::parse("https://example.test/").unwrap();
        let mut req = HttpRequest {
            url: "https://example.test/a".into(),
            method: "GET".into(),
            headers: vec![],
            body: None,
            ignore_tls_errors: false,
            max_bytes: 1,
            timeout_ms: 2000,
        };
        assert!(target(&base, &req, false).is_some());
        req.url = "https://other.test/a".into();
        assert!(target(&base, &req, false).is_none());
        req.url = "http://example.test/a".into();
        assert!(target(&base, &req, true).is_none());
        req.url = base.as_str().into();
        req.ignore_tls_errors = true;
        assert!(target(&base, &req, false).is_none());
    }
}
