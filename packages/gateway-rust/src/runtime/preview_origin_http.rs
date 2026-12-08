//! HTTP traffic between the managed browser and its pinned preview origin.
use super::{PreviewBrowserAuthority, connect_origin};
use axum::{
    body::Body,
    http::{
        HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Version, header,
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::future::BoxFuture;
use hyper::{body::Incoming, client::conn, server, service::service_fn, upgrade};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{convert::Infallible, io, net::SocketAddr, sync::Mutex, time::Duration};
use tokio::{net::UnixStream, sync::oneshot};
use url::Url;

const HEADER_DEADLINE: Duration = Duration::from_secs(5);
type RelayTask = BoxFuture<'static, ()>;

pub(super) struct Origin {
    destination: SocketAddr,
    host: HeaderValue,
    default_port_host: Option<HeaderValue>,
}

impl Origin {
    pub(super) fn new(url: &Url, destination: SocketAddr) -> io::Result<Self> {
        // HTTPS needs authenticated upstream TLS as well as a browser-side TLS endpoint.
        if url.scheme() != "http" {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Managed preview relay requires HTTP",
            ));
        }
        let host = url.host_str().ok_or(io::ErrorKind::InvalidInput)?;
        let authority = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        };
        let default_port_host = url.port().is_none().then(|| format!("{host}:80"));
        let parse = |value: &str| HeaderValue::from_str(value).map_err(io::Error::other);
        Ok(Self {
            destination,
            host: parse(&authority)?,
            default_port_host: default_port_host.as_deref().map(parse).transpose()?,
        })
    }

    pub(super) async fn serve(&self, stream: UnixStream, authority: &dyn PreviewBrowserAuthority) {
        let (driver, drive_upstream) = oneshot::channel();
        let (tunnel, bridge_upgrade) = oneshot::channel();
        let tasks = Mutex::new(Some((driver, tunnel)));
        let service = service_fn(|request| {
            // The response closes HTTP connections. Only an accepted upgrade keeps the stream.
            let tasks = tasks.lock().unwrap().take();
            async move {
                let response = match tasks {
                    Some((driver, tunnel)) => {
                        self.forward(request, authority, driver, tunnel).await
                    }
                    None => empty(StatusCode::BAD_REQUEST),
                };
                Ok::<_, Infallible>(response)
            }
        });
        let mut builder = server::conn::http1::Builder::new();
        builder
            .timer(TokioTimer::new())
            .header_read_timeout(HEADER_DEADLINE);
        let connection = builder
            .serve_connection(TokioIo::new(stream), service)
            .with_upgrades();
        let downstream = async {
            let _ = connection.await;
            run_task(bridge_upgrade).await;
        };
        tokio::pin!(downstream);
        tokio::select! {
            () = &mut downstream => {},
            () = run_task(drive_upstream) => downstream.await,
        }
    }

    fn accepts(&self, request: &Request<Incoming>) -> bool {
        let uri = request.uri();
        let mut hosts = request.headers().get_all(header::HOST).iter();
        let Some(host) = hosts.next() else {
            return false;
        };
        request.version() == Version::HTTP_11
            && !matches!(*request.method(), Method::CONNECT | Method::TRACE)
            && uri.scheme().is_none()
            && uri.authority().is_none()
            && uri.path().starts_with('/')
            && !uri.path().starts_with("//")
            && !uri.path().contains('\\')
            && hosts.next().is_none()
            && (host.as_bytes().eq_ignore_ascii_case(self.host.as_bytes())
                || self.default_port_host.as_ref().is_some_and(|default| {
                    host.as_bytes().eq_ignore_ascii_case(default.as_bytes())
                }))
    }

    async fn forward(
        &self,
        mut request: Request<Incoming>,
        authority: &dyn PreviewBrowserAuthority,
        driver: oneshot::Sender<RelayTask>,
        tunnel: oneshot::Sender<RelayTask>,
    ) -> Response<Body> {
        if !self.accepts(&request) {
            return empty(StatusCode::BAD_REQUEST);
        }
        let headers = request.headers();
        let upgrade_requested =
            headers.contains_key(header::UPGRADE) || connection_has(headers, "upgrade");
        let expected_accept = if upgrade_requested {
            let Some(key) = websocket_request_key(&request) else {
                return empty(StatusCode::BAD_REQUEST);
            };
            Some(tokio_tungstenite::tungstenite::handshake::derive_accept_key(key))
        } else {
            None
        };
        let Some(upstream) = connect_origin(self.destination, authority).await else {
            return empty(StatusCode::BAD_GATEWAY);
        };
        let Ok((mut sender, conn)) = conn::http1::handshake(TokioIo::new(upstream)).await else {
            return empty(StatusCode::BAD_GATEWAY);
        };
        let _ = driver.send(Box::pin(async move {
            let _ = conn.with_upgrades().await;
        }));
        let downstream_upgrade = upgrade_requested.then(|| upgrade::on(&mut request));
        let headers = request.headers_mut();
        strip_hop_headers(headers, upgrade_requested);
        headers.insert(header::HOST, self.host.clone());
        let Ok(mut response) = sender.send_request(request).await else {
            return empty(StatusCode::BAD_GATEWAY);
        };
        let switching = response.status() == StatusCode::SWITCHING_PROTOCOLS;
        if switching {
            let Some(downstream) = downstream_upgrade.filter(|_| {
                let headers = response.headers();
                websocket(headers)
                    && expected_accept.as_deref().is_some_and(|accept| {
                        single_header(headers, header::SEC_WEBSOCKET_ACCEPT)
                            .is_some_and(|value| value == accept)
                    })
            }) else {
                return empty(StatusCode::BAD_GATEWAY);
            };
            let upstream = upgrade::on(&mut response);
            let _ = tunnel.send(Box::pin(async move {
                if let Ok((downstream, upstream)) = tokio::try_join!(downstream, upstream) {
                    let _ = tokio::io::copy_bidirectional(
                        &mut TokioIo::new(downstream),
                        &mut TokioIo::new(upstream),
                    )
                    .await;
                }
            }));
        }
        strip_hop_headers(response.headers_mut(), switching);
        response.map(Body::new)
    }
}

async fn run_task(receiver: oneshot::Receiver<RelayTask>) {
    if let Ok(task) = receiver.await {
        task.await;
    }
}

fn empty(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
}

fn connection_tokens(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(',').map(str::trim))
}

fn connection_has(headers: &HeaderMap, token: &str) -> bool {
    connection_tokens(headers).any(|value| value.eq_ignore_ascii_case(token))
}

fn single_header(headers: &HeaderMap, name: HeaderName) -> Option<&HeaderValue> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

fn websocket(headers: &HeaderMap) -> bool {
    connection_has(headers, "upgrade")
        && single_header(headers, header::UPGRADE)
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"))
}

fn websocket_request_key(request: &Request<Incoming>) -> Option<&[u8]> {
    let headers = request.headers();
    if request.method() != Method::GET
        || !websocket(headers)
        || single_header(headers, header::SEC_WEBSOCKET_VERSION)
            != Some(&HeaderValue::from_static("13"))
        || headers.contains_key(header::TRANSFER_ENCODING)
        || headers
            .get_all(header::CONTENT_LENGTH)
            .iter()
            .any(|value| value != "0")
    {
        return None;
    }
    let key = single_header(headers, header::SEC_WEBSOCKET_KEY)?.as_bytes();
    let mut decoded = [0; 18];
    (key.len() == 24 && STANDARD.decode_slice(key, &mut decoded).ok() == Some(16)).then_some(key)
}

fn strip_hop_headers(headers: &mut HeaderMap, upgrade: bool) {
    let nominated: Vec<_> = connection_tokens(headers)
        .filter_map(|name| HeaderName::from_bytes(name.as_bytes()).ok())
        .collect();
    for name in nominated {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-authorization",
        "proxy-authenticate",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
    if upgrade {
        headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    } else {
        headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
}
