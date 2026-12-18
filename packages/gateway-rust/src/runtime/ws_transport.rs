//! WebSocket transport for the composed gateway and opt-in embedders.
//! The caller must supply trusted hub dependencies and close/drain it before the
//! shared database worker shuts down.
use crate::{
    routes::preview_proxy::LiveViewTarget,
    ws::{HandshakeOutcome, HandshakeRequest, WsHub, negotiate_handshake},
};
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{Response, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    routing::any,
};
use hyper_util::rt::TokioIo;
use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

struct StateData {
    closed: bool,
    active: usize,
}
struct Inner {
    hub: Arc<WsHub>,
    cors_origin: String,
    limit: usize,
    state: Mutex<StateData>,
    changed: watch::Sender<usize>,
    stop: watch::Sender<bool>,
}
/// Owns admission and all accepted upgrade tasks. Closing is synchronous;
/// `drain` waits until even pending HTTP upgrades have exited.
#[derive(Clone)]
pub struct WsTransport(Arc<Inner>);
struct Permit(Arc<Inner>);
impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().expect("websocket transport state");
        state.active -= 1;
        self.0.changed.send_replace(state.active);
    }
}
impl WsTransport {
    pub fn new(hub: Arc<WsHub>, max_connections: NonZeroUsize) -> Self {
        Self::with_origin_policy(hub, max_connections, String::new())
    }

    pub(crate) fn with_origin_policy(
        hub: Arc<WsHub>,
        max_connections: NonZeroUsize,
        cors_origin: String,
    ) -> Self {
        let (changed, _) = watch::channel(0);
        let (stop, _) = watch::channel(false);
        Self(Arc::new(Inner {
            hub,
            cors_origin,
            limit: max_connections.get(),
            state: Mutex::new(StateData {
                closed: false,
                active: 0,
            }),
            changed,
            stop,
        }))
    }
    pub(crate) fn hub(&self) -> Arc<WsHub> {
        self.0.hub.clone()
    }
    /// The router is opt-in. Its path comes from the configured hub.
    pub fn router(&self) -> Router {
        Router::new()
            .route(&self.0.hub.config().path, any(upgrade))
            .with_state(self.clone())
    }
    /// Keep the HTTP root (including its fallback) available to ordinary requests.
    pub(crate) fn mount_root_upgrade(&self, router: Router) -> Router {
        router.layer(from_fn_with_state(self.clone(), upgrade_root))
    }

    fn reserve(&self) -> Option<Permit> {
        let mut state = self.0.state.lock().expect("websocket transport state");
        if state.closed || state.active >= self.0.limit {
            return None;
        }
        state.active += 1;
        self.0.changed.send_replace(state.active);
        Some(Permit(self.0.clone()))
    }
    pub fn close(&self) {
        let mut state = self.0.state.lock().expect("websocket transport state");
        if !state.closed {
            state.closed = true;
            self.0.stop.send_replace(true);
            self.0.hub.stop();
        }
    }
    pub async fn drain(&self) {
        let mut changed = self.0.changed.subscribe();
        loop {
            if *changed.borrow_and_update() == 0 {
                return;
            }
            if changed.changed().await.is_err() {
                return;
            }
        }
    }
}

async fn upgrade_root(
    State(transport): State<WsTransport>,
    request: Request,
    next: Next,
) -> Response<Body> {
    if request.uri().path() == "/"
        && request
            .headers()
            .get(header::UPGRADE)
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"))
    {
        return upgrade_on_path(transport, request, "/").await;
    }
    next.run(request).await
}

async fn upgrade(State(transport): State<WsTransport>, request: Request) -> Response<Body> {
    let hub = transport.hub();
    upgrade_on_path(transport, request, &hub.config().path).await
}

async fn upgrade_on_path(transport: WsTransport, request: Request, path: &str) -> Response<Body> {
    let hub = transport.0.hub.clone();
    upgrade_with(
        transport,
        request,
        path,
        move |io, handshake, _stop| async move {
            let _ = hub
                .serve_upgraded_from(io, handshake.bearer_token(), handshake.client_surface())
                .await;
        },
    )
    .await
}

async fn upgrade_voice_assistant(
    State((transport, host)): State<(
        WsTransport,
        Arc<crate::runtime::voice_assistant_ws::VoiceAssistantHost>,
    )>,
    request: Request,
) -> Response<Body> {
    upgrade_with(
        transport,
        request,
        crate::runtime::voice_assistant_ws::VOICE_ASSISTANT_PATH,
        move |io, handshake, stop| host.serve(io, handshake, stop),
    )
    .await
}

impl WsTransport {
    /// `/ws/voice-assistant` shares this transport's origin policy, connection
    /// limit, shutdown signal and drain with the hub.
    pub(crate) fn voice_assistant_router(
        &self,
        host: Arc<crate::runtime::voice_assistant_ws::VoiceAssistantHost>,
    ) -> Router {
        Router::new()
            .route(
                crate::runtime::voice_assistant_ws::VOICE_ASSISTANT_PATH,
                any(upgrade_voice_assistant),
            )
            .with_state((self.clone(), host))
    }

    /// Opaque RFB WebSocket relay for `/api/live-view/{port}/websockify` and
    /// `/preview/{preview_token}/live/{port}/websockify`.
    pub(crate) fn live_view_router(
        &self,
        auth: crate::routes::auth::AuthState,
        live_ports: crate::routes::preview_proxy::PreviewPortRegistry,
    ) -> Router {
        Router::new()
            .route(
                "/api/live-view/{port}/websockify",
                any(upgrade_live_view_dev),
            )
            .route(
                "/preview/{token}/live/{port}/websockify",
                any(upgrade_live_view_token),
            )
            .with_state((self.clone(), auth, live_ports))
    }

    /// Opaque CDP WebSocket relay for `/preview/{preview_token}/devtools/{grant_id}/socket`.
    pub(crate) fn devtools_socket_router(
        &self,
        devtools: crate::routes::browser_devtools::BrowserDevToolsState,
    ) -> Router {
        Router::new()
            .route(
                "/preview/{preview_token}/devtools/{grant_id}/socket",
                any(upgrade_devtools_socket),
            )
            .with_state((self.clone(), devtools))
    }
}

async fn authenticate_ws_user(
    auth: &crate::routes::auth::AuthState,
    headers: &axum::http::HeaderMap,
    query: Option<String>,
) -> Option<String> {
    if let Ok(user) = crate::routes::auth::require_user(auth, headers).await {
        return Some(user.id);
    }
    let query = query?;
    let token = url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == "token")
        .map(|(_, v)| v.into_owned())
        .filter(|v| !v.is_empty())?;
    let secret = auth.signing_secret();
    let (claims_user, _) = crate::security::http_auth::verify_auth_token_claims_at(
        &token,
        &secret,
        crate::security::http_auth::current_timestamp(),
    )?;
    let uid = claims_user.id.clone();
    match auth
        .with_database(move |db| {
            Ok(crate::services::users::UserService::new(db)
                .find_by_id(&uid)?
                .is_some())
        })
        .await
    {
        Ok(true) => Some(claims_user.id),
        _ => None,
    }
}

async fn upgrade_live_view_dev(
    State((transport, auth, live_ports)): State<(
        WsTransport,
        crate::routes::auth::AuthState,
        crate::routes::preview_proxy::PreviewPortRegistry,
    )>,
    axum::extract::Path(port_param): axum::extract::Path<String>,
    request: Request,
) -> Response<Body> {
    let headers = request.headers().clone();
    let query = request.uri().query().map(str::to_owned);
    let Some(user_id) = authenticate_ws_user(&auth, &headers, query).await else {
        return response(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    upgrade_live_view(transport, live_ports, &user_id, port_param, request).await
}

async fn upgrade_live_view_token(
    State((transport, auth, live_ports)): State<(
        WsTransport,
        crate::routes::auth::AuthState,
        crate::routes::preview_proxy::PreviewPortRegistry,
    )>,
    axum::extract::Path((preview_token, port_param)): axum::extract::Path<(String, String)>,
    request: Request,
) -> Response<Body> {
    let secret = auth.signing_secret();
    let Some(user_id) = crate::security::preview_token::verify_preview_token(
        &preview_token,
        &format!("live:{port_param}"),
        &secret,
    ) else {
        return response(StatusCode::UNAUTHORIZED, "preview_access_required");
    };
    let owner = user_id.clone();
    match auth
        .with_database(move |db| {
            Ok(crate::services::users::UserService::new(db)
                .find_by_id(&owner)?
                .is_some())
        })
        .await
    {
        Ok(true) => {}
        _ => return response(StatusCode::UNAUTHORIZED, "preview_access_required"),
    }
    upgrade_live_view(transport, live_ports, &user_id, port_param, request).await
}

async fn upgrade_live_view(
    transport: WsTransport,
    live_ports: crate::routes::preview_proxy::PreviewPortRegistry,
    user_id: &str,
    port_param: String,
    request: Request,
) -> Response<Body> {
    let owner = user_id.to_owned();
    let Some(target) = live_ports.live_target(user_id, &port_param) else {
        return response(StatusCode::FORBIDDEN, "LIVE_VIEW_NOT_REGISTERED");
    };
    let req_path = request.uri().path().to_owned();
    // TS forwards the original query string to non-private loopback
    // upstreams (`websockify${token ? ... : requestUrl.search}`).
    let search = request
        .uri()
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    upgrade_with(
        transport,
        request,
        &req_path,
        move |io, _, stop| async move {
            match target {
                LiveViewTarget::Loopback(port) => {
                    let upstream = format!("ws://127.0.0.1:{port}/websockify{search}");
                    relay_opaque_ws(io, upstream, 16 << 20, stop, Some(move || {
                        matches!(live_ports.live_target(&owner, &port_param), Some(LiveViewTarget::Loopback(_)))
                    })).await;
                }
                LiveViewTarget::PrivateProfile { port, token } => {
                    let upstream = format!("ws://127.0.0.1:{port}/websockify?token={token}");
                    relay_opaque_ws(io, upstream, 16 << 20, stop, Some(move || {
                        matches!(live_ports.live_target(&owner, &port_param), Some(LiveViewTarget::PrivateProfile { token: current, .. }) if current == token)
                    })).await;
                }
                #[cfg(unix)]
                LiveViewTarget::Managed(access) => relay_managed_rfb(io, access, stop).await,
            }
        },
    )
    .await
}

#[cfg(unix)]
async fn relay_managed_rfb(
    client_io: TokioIo<hyper::upgrade::Upgraded>,
    access: crate::security::sandbox_manager::PreviewRfbAccess,
    mut stop: watch::Receiver<bool>,
) {
    if *stop.borrow_and_update() {
        return;
    }
    use std::time::Duration;
    use tokio_tungstenite::{
        WebSocketStream,
        tungstenite::protocol::{Role, WebSocketConfig},
    };

    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(16 << 20);
    cfg.max_frame_size = cfg.max_message_size;
    let mut client = WebSocketStream::from_raw_socket(client_io, Role::Server, Some(cfg)).await;
    tokio::select! {
        biased;
        _ = stop.changed() => {},
        _ = access.closed() => {},
        () = async {
            if let Ok(stream) = access.open().await {
                pump_rfb(&mut client, stream).await;
            }
        } => {},
    }
    let _ = tokio::time::timeout(Duration::from_millis(250), client.close(None)).await;
}

#[cfg(unix)]
async fn pump_rfb<S>(
    client: &mut tokio_tungstenite::WebSocketStream<S>,
    stream: tokio::io::DuplexStream,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_tungstenite::tungstenite::Message;
    let (mut output, mut input) = client.split();
    let (mut read, mut write) = tokio::io::split(stream);
    let to_browser = async {
        while let Some(Ok(frame)) = input.next().await {
            match frame {
                Message::Binary(data) => write.write_all(&data).await?,
                Message::Ping(_) | Message::Pong(_) => {}
                _ => break,
            }
        }
        std::io::Result::Ok(())
    };
    let to_client = async {
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n) = read.read(&mut buf).await {
            if n == 0
                || output
                    .send(Message::binary(buf[..n].to_vec()))
                    .await
                    .is_err()
            {
                break;
            }
        }
    };
    tokio::select! {
        _ = to_browser => {},
        () = to_client => {},
    }
}

async fn upgrade_devtools_socket(
    State((transport, devtools)): State<(
        WsTransport,
        crate::routes::browser_devtools::BrowserDevToolsState,
    )>,
    axum::extract::Path((preview_token, grant_id)): axum::extract::Path<(String, String)>,
    request: Request,
) -> Response<Body> {
    let Some((endpoint, target_id)) = devtools.authorized_upstream(&grant_id, &preview_token)
    else {
        return response(
            StatusCode::FORBIDDEN,
            "DevTools access expired or browser control changed.",
        );
    };
    // TS: endpoint.protocol swapped to ws/wss and pathname replaced with
    // /devtools/page/{targetId} (any endpoint path/query dropped).
    let ws_scheme = if endpoint.starts_with("https://") {
        "wss"
    } else if endpoint.starts_with("http://") {
        "ws"
    } else {
        return response(StatusCode::BAD_GATEWAY, "Invalid browser endpoint.");
    };
    let origin = crate::routes::browser_devtools::endpoint_origin(&endpoint);
    let authority = origin.split("://").nth(1).unwrap_or(origin);
    let upstream = format!("{ws_scheme}://{authority}/devtools/page/{target_id}");
    let req_path = request.uri().path().to_owned();
    upgrade_with(
        transport,
        request,
        &req_path,
        move |io, _handshake, stop| {
            let active = move || {
                devtools
                    .authorized_upstream(&grant_id, &preview_token)
                    .is_some()
            };
            relay_opaque_ws(io, upstream, 32 << 20, stop, Some(active))
        },
    )
    .await
}

async fn relay_opaque_ws(
    client_io: TokioIo<hyper::upgrade::Upgraded>,
    upstream_url: String,
    max_frame_bytes: usize,
    mut stop: watch::Receiver<bool>,
    authority: Option<impl Fn() -> bool + Sync>,
) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        WebSocketStream, connect_async_with_config,
        tungstenite::protocol::{Role, WebSocketConfig},
    };
    let active = || authority.as_ref().is_none_or(|check| check());
    if !active() {
        return;
    }
    let keep_authority = async {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
        loop {
            tick.tick().await;
            if !active() {
                return;
            }
        }
    };
    let forward = async {
        let mut cfg = WebSocketConfig::default();
        cfg.max_message_size = Some(max_frame_bytes);
        cfg.max_frame_size = Some(max_frame_bytes);
        let mut client = WebSocketStream::from_raw_socket(client_io, Role::Server, Some(cfg)).await;
        let connected = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            connect_async_with_config(&upstream_url, Some(cfg), false),
        )
        .await;
        let Ok(Ok((mut upstream, _))) = connected else {
            let _ = client.close(None).await;
            return;
        };
        loop {
            tokio::select! {
                _ = stop.changed() => {
                    let _ = client.close(None).await;
                    let _ = upstream.close(None).await;
                    break;
                }
                msg = client.next() => match msg {
                    Some(Ok(frame)) if active() => {
                        let is_close = frame.is_close();
                        if upstream.send(frame).await.is_err() || is_close {
                            break;
                        }
                    }
                    _ => {
                        let _ = upstream.close(None).await;
                        break;
                    }
                },
                msg = upstream.next() => match msg {
                    Some(Ok(frame)) if active() => {
                        let is_close = frame.is_close();
                        if client.send(frame).await.is_err() || is_close {
                            break;
                        }
                    }
                    _ => {
                        let _ = client.close(None).await;
                        break;
                    }
                }
            }
        }
    };
    // Dropping the relay on revocation cancels an outstanding connect or send.
    tokio::select! {
        biased;
        () = keep_authority, if authority.is_some() => {},
        () = forward => {},
    }
}

/// Admit one upgrade and hand the raw stream to `serve`. `serve` receives the
/// transport's stop signal and must return once it flips.
async fn upgrade_with<F, Fut>(
    transport: WsTransport,
    mut request: Request,
    path: &str,
    serve: F,
) -> Response<Body>
where
    F: FnOnce(TokioIo<hyper::upgrade::Upgraded>, HandshakeRequest, watch::Receiver<bool>) -> Fut
        + Send
        + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let headers = request
        .headers()
        .iter()
        .map(|(k, v)| v.to_str().map(|v| (k.to_string(), v.to_owned())))
        .collect::<Result<Vec<_>, _>>();
    let Ok(headers) = headers else {
        return response(StatusCode::BAD_REQUEST, "invalid header");
    };
    let handshake = HandshakeRequest {
        method: request.method().to_string(),
        target: request.uri().to_string(),
        headers,
    };
    if request.headers().get_all(header::ORIGIN).iter().count() > 1 {
        return response(StatusCode::FORBIDDEN, "forbidden request origin");
    }
    let allowed = crate::security::request_origin::is_allowed_request_origin(
        handshake.header("origin"),
        handshake.header("host"),
        &transport.0.cors_origin,
    ) || (path == "/" && transport.0.hub.admits_mobile_origin(&handshake).await);
    if !allowed {
        return response(StatusCode::FORBIDDEN, "forbidden request origin");
    }
    let accept = match negotiate_handshake(&handshake, path) {
        HandshakeOutcome::Accepted { accept_key } => accept_key,
        HandshakeOutcome::Rejected { status, body, .. } => {
            return response(
                StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
                &body,
            );
        }
    };
    let Some(permit) = transport.reserve() else {
        return response(StatusCode::SERVICE_UNAVAILABLE, "websocket unavailable");
    };
    let mut stop = transport.0.stop.subscribe();
    let serving = transport.0.stop.subscribe();
    let upgraded = hyper::upgrade::on(&mut request);
    tokio::spawn(async move {
        let _permit = permit;
        if *stop.borrow_and_update() {
            return;
        }
        tokio::select! {
            result = upgraded => if let Ok(stream) = result { serve(TokioIo::new(stream), handshake, serving).await; },
            _ = stop.changed() => {}
        }
    });
    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .header("sec-websocket-accept", accept)
        .body(Body::empty())
        .expect("valid handshake response")
}
fn response(status: StatusCode, body: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(Body::from(body.to_owned()))
        .expect("valid response")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ws::WsHubConfig;
    use std::{future::IntoFuture, time::Duration};

    #[tokio::test]
    async fn focused_transport_upgrade_closes_and_drains() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let transport = WsTransport::new(
            Arc::new(WsHub::new(WsHubConfig::default())),
            NonZeroUsize::new(1).unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(axum::serve(listener, transport.router()).into_future());
        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        client.write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
        let mut response = vec![0; 1024];
        let n = tokio::time::timeout(Duration::from_secs(2), client.read(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(
            std::str::from_utf8(&response[..n])
                .unwrap()
                .starts_with("HTTP/1.1 101")
        );
        transport.close();
        tokio::time::timeout(Duration::from_secs(2), transport.drain())
            .await
            .unwrap();
        server.abort();
        let _ = server.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn private_rfb_relays_binary_both_ways_and_rejects_text() {
        use futures_util::{SinkExt, StreamExt};
        use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};
        use tokio_tungstenite::{
            WebSocketStream,
            tungstenite::{Message, protocol::Role},
        };

        tokio::time::timeout(Duration::from_secs(2), async {
            let (wire, peer) = duplex(1024);
            let (stream, mut rfb) = duplex(1024);
            let mut socket = WebSocketStream::from_raw_socket(wire, Role::Server, None).await;
            let mut client = WebSocketStream::from_raw_socket(peer, Role::Client, None).await;
            let relay = tokio::spawn(async move { pump_rfb(&mut socket, stream).await });

            let greeting = b"RFB 003.008\n";
            rfb.write_all(greeting).await.unwrap();
            assert_eq!(
                client.next().await.unwrap().unwrap(),
                Message::binary(&greeting[..])
            );
            client.send(Message::binary(&greeting[..])).await.unwrap();
            let mut received = [0; 12];
            rfb.read_exact(&mut received).await.unwrap();
            assert_eq!(&received, greeting);

            client.send(Message::text("RFB 003.008")).await.unwrap();
            relay.await.unwrap();
            assert_eq!(rfb.read(&mut received).await.unwrap(), 0);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn focused_transport_close_blocks_admission_and_drains_permits() {
        let transport = WsTransport::new(
            Arc::new(WsHub::new(WsHubConfig::default())),
            NonZeroUsize::new(1).unwrap(),
        );
        let permit = transport.reserve().unwrap();
        assert!(transport.reserve().is_none());
        transport.close();
        assert!(transport.reserve().is_none());
        assert!(
            tokio::time::timeout(Duration::from_millis(20), transport.drain())
                .await
                .is_err()
        );
        drop(permit);
        tokio::time::timeout(Duration::from_secs(1), transport.drain())
            .await
            .unwrap();
    }
}
