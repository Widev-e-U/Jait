//! The SDK owns framing, initialization, cancellation and session headers.
//! Keep address policy, process authority and definition approval in Jait.
use super::{
    Config,
    manifest::{Builder, Manifest},
};
use crate::{
    execution::process_runner::ProcessCancellation,
    security::ssrf_guard::SsrfGuard,
    tools::mcp_bridge::{McpCallResult, serialize_tool_result},
};
use reqwest::{
    Client, Url,
    header::{HeaderName, HeaderValue},
};
use rmcp::{
    ClientCacheConfig, ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient,
    model::{
        CallToolRequestParams, ClientConfig, Implementation, PaginatedRequestParams,
        ProtocolVersion,
    },
    service::{NotificationContext, RunningService},
    transport::{
        StreamableHttpClientTransport, TokioChildProcess,
        streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    path::Path,
    process::Stdio,
    time::Duration,
};

struct Handler(ProcessCancellation);
impl ClientHandler for Handler {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            Default::default(),
            Implementation::new("jait-gateway", crate::VERSION),
        )
        .with_protocol_version(ProtocolVersion::V_2025_11_25)
    }
    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.0.cancel();
    }
}

pub(super) struct ClientSession {
    service: RunningService<RoleClient, Handler>,
    changed: ProcessCancellation,
}

pub(super) const LIMIT: usize = 2 * 1024 * 1024;
type Http = StreamableHttpClientTransport<Client>;

fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
pub(super) fn validate_url(raw: &str, local_operator: bool) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let host = url.host_str()?.trim_matches(['[', ']']);
    if !(local_operator && loopback(host)) {
        SsrfGuard::default().validate(raw).ok()?;
    }
    Some(url)
}

pub(super) fn headers(config: &Config) -> Option<HashMap<HeaderName, HeaderValue>> {
    if config.headers.len() > 64 {
        return None;
    }
    let mut result = HashMap::new();
    for (name, value) in &config.headers {
        let header = HeaderName::from_bytes(name.as_bytes()).ok()?;
        if matches!(
            header.as_str(),
            "host"
                | "connection"
                | "content-length"
                | "transfer-encoding"
                | "content-type"
                | "accept"
                | "te"
                | "trailer"
                | "upgrade"
                | "proxy-authorization"
                | "proxy-connection"
                | "last-event-id"
        ) || header.as_str().starts_with("mcp-")
            || value.len() > 8192
        {
            return None;
        }
        let mut value = HeaderValue::from_str(value).ok()?;
        value.set_sensitive(true);
        if result.insert(header, value).is_some() {
            return None;
        }
    }
    Some(result)
}

pub(super) async fn endpoint(
    config: &Config,
    operator: bool,
) -> Option<(Client, Url, HashMap<HeaderName, HeaderValue>)> {
    let url = validate_url(config.url.as_deref()?, operator)?;
    let host = url.host_str()?.trim_matches(['[', ']']);
    let local = operator && loopback(host);
    if !config.headers.is_empty() && url.scheme() != "https" && !local {
        return None;
    }
    let headers = headers(config)?;
    let addresses = tokio::net::lookup_host((host, url.port_or_known_default()?))
        .await
        .ok()?
        .take(33)
        .collect::<Vec<_>>();
    if addresses.is_empty() || addresses.len() > 32 {
        return None;
    }
    // Pin exactly the addresses checked here. A DNS change between validation
    // and sending an authenticated request cannot switch to a private host.
    for address in &addresses {
        if local {
            if !address.ip().is_loopback() {
                return None;
            }
        } else {
            SsrfGuard::default()
                .validate(&format!("https://{address}/"))
                .ok()?;
        }
    }
    let client = Client::builder()
        .no_proxy()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &addresses)
        .connect_timeout(Duration::from_secs(3))
        .read_timeout(Duration::from_secs(30))
        .build()
        .ok()?;
    Some((client, url, headers))
}

async fn http(config: &Config, operator: bool) -> Option<Http> {
    let (client, url, headers) = endpoint(config, operator).await?;
    let transport = StreamableHttpClientTransportConfig::with_uri(url.as_str().to_owned())
        .custom_headers(headers)
        .max_concurrent_requests(4)
        .max_json_response_size(LIMIT)
        .max_sse_event_size(LIMIT)
        .max_error_response_size(4096)
        .reinit_on_expired_session(false);
    Some(StreamableHttpClientTransport::with_client(
        client, transport,
    ))
}

fn stdio(config: &Config, root: &Path) -> Option<TokioChildProcess> {
    let executable = config.command.as_deref()?.trim();
    if executable.is_empty() || config.args.len() > 256 || config.env.len() > 128 {
        return None;
    }
    let mut command = tokio::process::Command::new(executable);
    let cwd = config
        .cwd
        .as_deref()
        .map_or_else(|| root.to_path_buf(), |s| root.join(s));
    if !cwd.is_absolute()
        || !cwd
            .canonicalize()
            .ok()?
            .starts_with(root.canonicalize().ok()?)
    {
        return None;
    }
    command.kill_on_drop(true).env_clear().current_dir(cwd);
    for name in [
        "HOME",
        "PATH",
        "USER",
        "SHELL",
        "SystemRoot",
        "USERPROFILE",
        "PATHEXT",
        "LOCALAPPDATA",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.args(&config.args).envs(&config.env);
    let (transport, _) = TokioChildProcess::builder(command)
        .stderr(Stdio::null())
        .max_line_length(LIMIT)
        .spawn()
        .ok()?;
    Some(transport)
}

impl ClientSession {
    pub(super) async fn connect(
        config: &Config,
        root: &Path,
        operator: bool,
        trusted_stdio: bool,
    ) -> Option<Self> {
        let changed = ProcessCancellation::default();
        let handler = Handler(changed.clone());
        let lifecycle = ClientLifecycleMode::Initialize;
        let service = match config.transport.as_str() {
            "streamable-http" | "http" => handler
                .serve_with_lifecycle(http(config, operator).await?, lifecycle)
                .await
                .ok()?,
            "sse" => handler
                .serve_with_lifecycle(super::legacy::transport(config, operator).await?, lifecycle)
                .await
                .ok()?,
            "stdio" if trusted_stdio => handler
                .serve_with_lifecycle(stdio(config, root)?, lifecycle)
                .await
                .ok()?,
            _ => return None,
        };
        // A recheck must reach the server, including when a peer advertises a
        // cache TTL. Never authorize a call using a stale list after a fault.
        service
            .peer()
            .set_response_cache_config(ClientCacheConfig::disabled())
            .await;
        Some(Self { service, changed })
    }

    pub(super) fn ready(&self) -> bool {
        !self.changed.is_cancelled() && !self.service.is_closed()
    }
    pub(super) fn revoke(&self) {
        self.changed.cancel();
        self.service.cancellation_token().cancel();
    }

    pub(super) async fn manifest(&self) -> Option<Manifest> {
        let mut builder = Builder::default();
        let mut seen = HashSet::new();
        let mut cursor = None;
        loop {
            if !self.ready() {
                return None;
            }
            let params = cursor.map(|id| PaginatedRequestParams::default().with_cursor(Some(id)));
            let page = self.service.peer().list_tools(params).await.ok()?;
            for tool in page.tools {
                builder.add(tool)?;
            }
            let Some(next) = page.next_cursor.filter(|s| !s.is_empty()) else {
                break;
            };
            if next.len() > 4096 || seen.len() >= 100 || !seen.insert(next.clone()) {
                return None;
            }
            cursor = Some(next);
        }
        self.ready().then(|| builder.finish()).flatten()
    }

    pub(super) async fn call(&self, name: &str, args: Value) -> Option<Value> {
        let Value::Object(args) = args else {
            return None;
        };
        if !self.ready() {
            return None;
        }
        let request = CallToolRequestParams::new(name.to_owned()).with_arguments(args);
        let result = tokio::select! {biased;
            _=self.changed.wait_cancelled()=>return None,
            result=self.service.peer().call_tool_once(request)=>result.ok()?,
        };
        let rmcp::model::CallToolResponse::Complete(result) = result else {
            return None;
        };
        let raw: McpCallResult = serde_json::from_value(serde_json::to_value(result).ok()?).ok()?;
        let rendered = serialize_tool_result(&raw);
        let mut reply =
            json!({"ok":rendered.ok,"message":String::from_utf16_lossy(&rendered.message.0)});
        if let Some(data) = rendered.data {
            reply["data"] = data;
        }
        self.ready().then_some(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_stored_operator_endpoint_can_reach_loopback() {
        assert!(validate_url("http://127.0.0.1:8123/mcp", true).is_some());
        assert!(validate_url("http://[::1]:8123/mcp", false).is_none());
        for url in [
            "http://10.0.0.1/",
            "http://169.254.169.254/",
            "file:///tmp/x",
            "https://user:pass@example.org",
            "http://[::ffff:10.0.0.1]",
        ] {
            assert!(validate_url(url, true).is_none());
        }
    }
    #[test]
    fn config_headers_cannot_take_over_transport_or_leak_tokens_in_debug() {
        let mut config = Config::default();
        config
            .headers
            .insert("Authorization".into(), "Bearer fixture-token".into());
        assert!(!format!("{:?}", headers(&config).unwrap()).contains("fixture-token"));
        for key in [
            "Host",
            "Mcp-Session-Id",
            "Transfer-Encoding",
            "authorization",
        ] {
            config.headers.insert(key.into(), "other".into());
            assert!(headers(&config).is_none());
            config.headers.remove(key);
        }
    }
}
