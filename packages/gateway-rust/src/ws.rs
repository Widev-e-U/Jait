//! Gateway websocket hub.
//!
//! Partial implementation of `packages/gateway/src/ws.ts`. This module is not
//! contract complete: resource subscriptions fail closed unless authorization is
//! integrated, and transport, node lifecycle and client parity remain open.
//! Dispatcher cancellation depends on the injected implementation honoring drop.
mod filesystem_requests;
mod remote_ops;

use crate::security::control_access::is_virtual_consent_session;
pub use filesystem_requests::FilesystemRequestError;
use filesystem_requests::PendingFilesystemRead;
use remote_ops::{PendingRemoteOp, RemoteOpKind};

use crate::{
    runtime::node_ws::GATEWAY_NODE_ID,
    services::{
        node_credentials,
        node_permissions::{NodeCapability, is_allowed_device_name, normalize_device_name},
        node_state_manager::{
            CapabilityUpdate, FilesystemRegistration, NODE_PROTOCOL_VERSION, NodePlatform,
            NodeRole, NodeState, NodeSurfaceType, UpsertNodeInput,
        },
    },
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{broadcast, mpsc, oneshot},
};

/// RFC 6455 handshake GUID.
pub const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// Close code used when a client fails authentication/authorisation (`4001`).
pub const CLOSE_UNAUTHORIZED: u16 = 4001;
/// Close code used when the gateway goes away (`1001`).
pub const CLOSE_GOING_AWAY: u16 = 1001;
/// Default heartbeat interval (`ws.ts`: 30 s ping sweep).
pub const DEFAULT_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);
/// Default deadline for a pong before the socket is terminated.
pub const DEFAULT_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(60);
/// Default maximum reassembled message size (8 MiB).
pub const DEFAULT_MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
/// Default bound of the per-connection outbound queue.
pub const DEFAULT_OUTBOUND_CAPACITY: usize = 256;
/// Default timeout for a node terminal operation.
pub const DEFAULT_TERMINAL_OP_TIMEOUT: Duration = Duration::from_secs(15);
/// Default deadline for the HTTP upgrade request.
pub const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum time to attempt a close frame before dropping the transport.
const CLOSE_WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const NODE_UPDATE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_PENDING_NODE_UPDATES: usize = 128;
const RECONNECT_SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Transport/protocol failure on a websocket connection.
#[derive(Debug)]
pub enum WsError {
    Io(std::io::Error),
    Protocol(String),
    TooLarge { len: u64, max: usize },
    Disconnected,
}

impl std::fmt::Display for WsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io error: {error}"),
            Self::Protocol(message) => write!(f, "protocol error: {message}"),
            Self::TooLarge { len, max } => {
                write!(f, "websocket message of {len} bytes exceeds limit {max}")
            }
            Self::Disconnected => write!(f, "websocket disconnected"),
        }
    }
}

impl std::error::Error for WsError {}

impl From<std::io::Error> for WsError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

// ---------------------------------------------------------------------------
// Handshake
// ---------------------------------------------------------------------------

/// Parsed HTTP upgrade request.
#[derive(Clone, Debug)]
pub struct HandshakeRequest {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
}

impl HandshakeRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Request path without the query string.
    pub fn path(&self) -> &str {
        match self.target.split_once('?') {
            Some((path, _)) => path,
            None => &self.target,
        }
    }

    fn query_value(&self, name: &str) -> Option<String> {
        let (_, query) = self.target.split_once('?')?;
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key) == name).then(|| percent_decode(value))
        })
    }

    /// Select the first query token, then the bearer header, then the cookie.
    pub fn bearer_token(&self) -> Option<String> {
        let query_token = self.query_value("token");
        let header_token = || {
            self.header("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
                .map(str::to_owned)
        };
        let cookie_token = || {
            self.header("cookie").and_then(|value| {
                value
                    .split(';')
                    .map(str::trim)
                    .find_map(|part| part.strip_prefix("jait_token=").map(str::to_owned))
            })
        };
        query_token
            .or_else(header_token)
            .or_else(cookie_token)
            .filter(|token| !token.is_empty())
    }

    /// The first `surface` query value when it names a known client app, else `unknown`
    /// (`ws.ts` `parseClientSurface`). It only tailors notifications and grants nothing.
    pub fn client_surface(&self) -> &'static str {
        let value = self.query_value("surface");
        match value.as_deref() {
            Some("desktop") => "desktop",
            Some("web") => "web",
            Some("mobile") => "mobile",
            Some("tui") => "tui",
            _ => "unknown",
        }
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    Err(_) => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read (at most 16 KiB of) an HTTP upgrade request head.
pub async fn read_handshake<R>(reader: &mut R) -> Result<HandshakeRequest, WsError>
where
    R: AsyncRead + Unpin,
{
    const MAX_HEAD: usize = 16 * 1024;
    let mut buffer = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        let read = reader.read(&mut byte).await?;
        if read == 0 {
            return Err(WsError::Disconnected);
        }
        buffer.push(byte[0]);
        if buffer.len() >= 4 && buffer.ends_with(b"\r\n\r\n") {
            break;
        }
        if buffer.len() > MAX_HEAD {
            return Err(WsError::TooLarge {
                len: buffer.len() as u64,
                max: MAX_HEAD,
            });
        }
    }
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    Ok(HandshakeRequest {
        method,
        target,
        headers,
    })
}

/// Result of validating an upgrade request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandshakeOutcome {
    Accepted {
        accept_key: String,
    },
    Rejected {
        status: u16,
        reason: &'static str,
        body: String,
    },
}

impl HandshakeOutcome {
    pub fn accept_key(&self) -> Option<&str> {
        match self {
            Self::Accepted { accept_key } => Some(accept_key),
            Self::Rejected { .. } => None,
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::Accepted { .. } => 101,
            Self::Rejected { status, .. } => *status,
        }
    }
}

/// Validate the upgrade request against the hub path, mirroring the
/// `server.on("upgrade")` checks in `ws.ts` (method, path, version, key).
pub fn negotiate_handshake(request: &HandshakeRequest, expected_path: &str) -> HandshakeOutcome {
    let reject = |status: u16, reason: &'static str, body: &str| HandshakeOutcome::Rejected {
        status,
        reason,
        body: body.to_string(),
    };
    if !request.method.eq_ignore_ascii_case("GET") {
        return reject(405, "Method Not Allowed", "websocket upgrade requires GET");
    }
    if request.path() != expected_path {
        return reject(404, "Not Found", "unknown websocket endpoint");
    }
    let upgrade = request.header("upgrade").unwrap_or_default();
    if !upgrade.eq_ignore_ascii_case("websocket") {
        return reject(400, "Bad Request", "missing Upgrade: websocket");
    }
    let connection = request.header("connection").unwrap_or_default();
    if !connection
        .split(',')
        .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    {
        return reject(400, "Bad Request", "missing Connection: Upgrade");
    }
    match request.header("sec-websocket-version") {
        Some("13") => {}
        Some(_) => {
            return reject(
                426,
                "Upgrade Required",
                "unsupported websocket version, expected 13",
            );
        }
        None => return reject(400, "Bad Request", "missing Sec-WebSocket-Version"),
    }
    let Some(key) = request.header("sec-websocket-key") else {
        return reject(400, "Bad Request", "missing Sec-WebSocket-Key");
    };
    match BASE64.decode(key.trim()) {
        Ok(decoded) if decoded.len() == 16 => HandshakeOutcome::Accepted {
            accept_key: sha1_accept_key(key.trim()),
        },
        _ => reject(400, "Bad Request", "invalid Sec-WebSocket-Key"),
    }
}

/// Encode a complete `101 Switching Protocols` response.
pub fn switching_protocols_response(accept_key: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept_key}\r\n\r\n"
    )
    .into_bytes()
}

/// Encode an HTTP rejection for a failed upgrade.
pub fn rejection_response(status: u16, reason: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// `Sec-WebSocket-Accept`: base64(SHA-1(key + GUID)).
pub fn sha1_accept_key(client_key: &str) -> String {
    let mut input = String::with_capacity(client_key.len() + WS_GUID.len());
    input.push_str(client_key);
    input.push_str(WS_GUID);
    BASE64.encode(sha1(input.as_bytes()))
}

/// Minimal SHA-1 (FIPS 180-4). Vendored because the crate has no `sha1`
/// dependency and RFC 6455 mandates SHA-1 for the accept key.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.chunks(64) {
        let mut w = [0u32; 80];
        for index in 0..16 {
            w[index] = u32::from_be_bytes([
                chunk[index * 4],
                chunk[index * 4 + 1],
                chunk[index * 4 + 2],
                chunk[index * 4 + 3],
            ]);
        }
        for index in 16..80 {
            w[index] = (w[index - 3] ^ w[index - 8] ^ w[index - 14] ^ w[index - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (index, word) in w.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (index, word) in h.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------

/// Websocket opcode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpCode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl OpCode {
    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte & 0x0f {
            0x0 => Some(Self::Continuation),
            0x1 => Some(Self::Text),
            0x2 => Some(Self::Binary),
            0x8 => Some(Self::Close),
            0x9 => Some(Self::Ping),
            0xa => Some(Self::Pong),
            _ => None,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            Self::Continuation => 0x0,
            Self::Text => 0x1,
            Self::Binary => 0x2,
            Self::Close => 0x8,
            Self::Ping => 0x9,
            Self::Pong => 0xa,
        }
    }

    pub fn is_control(self) -> bool {
        matches!(self, Self::Close | Self::Ping | Self::Pong)
    }
}

/// A complete (reassembled) websocket message or control frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub opcode: OpCode,
    pub payload: Vec<u8>,
    pub masked: bool,
}

impl Frame {
    pub fn text(&self) -> Option<&str> {
        if self.opcode == OpCode::Text {
            std::str::from_utf8(&self.payload).ok()
        } else {
            None
        }
    }

    pub fn close_code(&self) -> Option<u16> {
        if self.opcode != OpCode::Close || self.payload.len() < 2 {
            return None;
        }
        Some(u16::from_be_bytes([self.payload[0], self.payload[1]]))
    }
}

/// Serialise a server->client frame (never masked).
pub fn encode_frame(opcode: OpCode, payload: &[u8]) -> Vec<u8> {
    encode_frame_masked(opcode, payload, None)
}

fn encode_frame_masked(opcode: OpCode, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode.as_byte());
    let mask_bit = if mask.is_some() { 0x80 } else { 0x00 };
    match payload.len() {
        len @ 0..=125 => out.push(mask_bit | len as u8),
        len @ 126..=65535 => {
            out.push(mask_bit | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        }
        len => {
            out.push(mask_bit | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
    match mask {
        Some(key) => {
            out.extend_from_slice(&key);
            out.extend(
                payload
                    .iter()
                    .enumerate()
                    .map(|(index, byte)| byte ^ key[index % 4]),
            );
        }
        None => out.extend_from_slice(payload),
    }
    out
}

/// Write a server->client frame.
pub async fn write_frame<W>(writer: &mut W, opcode: OpCode, payload: &[u8]) -> Result<(), WsError>
where
    W: AsyncWrite + Unpin,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        writer.write_all(&encode_frame(opcode, payload)).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| WsError::Protocol("websocket write timed out".into()))??;
    Ok(())
}

/// Write a client->server frame; the RFC requires client frames to be masked.
pub async fn write_client_frame<W>(
    writer: &mut W,
    opcode: OpCode,
    payload: &[u8],
    mask: [u8; 4],
) -> Result<(), WsError>
where
    W: AsyncWrite + Unpin,
{
    writer
        .write_all(&encode_frame_masked(opcode, payload, Some(mask)))
        .await?;
    writer.flush().await?;
    Ok(())
}

/// Write a close frame carrying `code`/`reason` (server side, unmasked).
pub async fn write_close<W>(writer: &mut W, code: u16, reason: &str) -> Result<(), WsError>
where
    W: AsyncWrite + Unpin,
{
    let mut payload = Vec::with_capacity(2 + reason.len());
    payload.extend_from_slice(&code.to_be_bytes());
    payload.extend_from_slice(reason.as_bytes());
    write_frame(writer, OpCode::Close, &payload).await
}

/// Read one logical message, reassembling fragments. Returns `Ok(None)` on a
/// clean EOF before the first byte of a frame. This stateless helper rejects
/// control frames interleaved with fragments; the connection driver retains state.
pub async fn read_frame<R>(
    reader: &mut R,
    max_message_bytes: usize,
) -> Result<Option<Frame>, WsError>
where
    R: AsyncRead + Unpin,
{
    let mut fragmented = None;
    let frame = read_frame_inner(reader, max_message_bytes, false, &mut fragmented).await?;
    if fragmented.is_some() {
        return Err(WsError::Protocol(
            "interleaved control frame requires persistent reader state".into(),
        ));
    }
    Ok(frame)
}

async fn read_frame_inner<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_message_bytes: usize,
    require_mask: bool,
    fragmented: &mut Option<(OpCode, Vec<u8>)>,
) -> Result<Option<Frame>, WsError> {
    loop {
        let mut head = [0u8; 2];
        match reader.read_exact(&mut head).await {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(WsError::Io(error)),
        }
        let fin = head[0] & 0x80 != 0;
        let reserved = head[0] & 0x70;
        if reserved != 0 {
            return Err(WsError::Protocol(
                "reserved bits must be zero (no extensions negotiated)".into(),
            ));
        }
        let Some(opcode) = OpCode::from_byte(head[0]) else {
            return Err(WsError::Protocol(format!(
                "unknown opcode 0x{:x}",
                head[0] & 0x0f
            )));
        };
        let masked = head[1] & 0x80 != 0;
        if require_mask && !masked {
            return Err(WsError::Protocol("client frames must be masked".into()));
        }
        let length_marker = head[1] & 0x7f;
        let length = match length_marker {
            0..=125 => u64::from(length_marker),
            126 => {
                let mut bytes = [0u8; 2];
                reader.read_exact(&mut bytes).await?;
                u64::from(u16::from_be_bytes(bytes))
            }
            _ => {
                let mut bytes = [0u8; 8];
                reader.read_exact(&mut bytes).await?;
                u64::from_be_bytes(bytes)
            }
        };
        if (length_marker == 126 && length < 126)
            || (length_marker == 127 && (length < 65536 || length >> 63 != 0))
        {
            return Err(WsError::Protocol("invalid frame length encoding".into()));
        }
        if opcode.is_control() && (!fin || length > 125) {
            return Err(WsError::Protocol("invalid control frame".into()));
        }
        if length > max_message_bytes as u64 {
            return Err(WsError::TooLarge {
                len: length,
                max: max_message_bytes,
            });
        }
        let mask = if masked {
            let mut key = [0u8; 4];
            reader.read_exact(&mut key).await?;
            Some(key)
        } else {
            None
        };
        let mut payload = vec![0u8; length as usize];
        reader.read_exact(&mut payload).await?;
        if let Some(key) = mask {
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= key[index % 4];
            }
        }

        if opcode.is_control() {
            if !fin {
                return Err(WsError::Protocol(
                    "control frames must not be fragmented".into(),
                ));
            }
            if payload.len() > 125 {
                return Err(WsError::Protocol("control frame payload too long".into()));
            }
            return Ok(Some(Frame {
                opcode,
                payload,
                masked,
            }));
        }

        match (&mut *fragmented, opcode) {
            (None, OpCode::Continuation) => {
                return Err(WsError::Protocol(
                    "continuation frame without a start frame".into(),
                ));
            }
            (Some(_), OpCode::Text | OpCode::Binary) => {
                return Err(WsError::Protocol(
                    "new data frame while a fragmented message is open".into(),
                ));
            }
            (None, start) => {
                if fin {
                    return Ok(Some(Frame {
                        opcode: start,
                        payload,
                        masked,
                    }));
                }
                *fragmented = Some((start, payload));
            }
            (Some((start, buffer)), OpCode::Continuation) => {
                let combined = buffer.len().saturating_add(payload.len());
                if combined > max_message_bytes {
                    return Err(WsError::TooLarge {
                        len: combined as u64,
                        max: max_message_bytes,
                    });
                }
                buffer.extend_from_slice(&payload);
                if fin {
                    let (opcode, payload) = fragmented.take().expect("fragment state");
                    return Ok(Some(Frame {
                        opcode,
                        payload,
                        masked,
                    }));
                }
                let _ = start;
            }
            (Some(_), _) => unreachable!("control frames returned above"),
        }
    }
}

// ---------------------------------------------------------------------------
// Envelope helpers
// ---------------------------------------------------------------------------

fn now_iso8601() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn envelope(kind: &str, session_id: Option<&str>, payload: Value) -> Value {
    let mut map = Map::new();
    map.insert("type".into(), Value::String(kind.to_string()));
    map.insert(
        "sessionId".into(),
        session_id
            .map(|id| Value::String(id.to_string()))
            .unwrap_or(Value::Null),
    );
    map.insert("timestamp".into(), Value::String(now_iso8601()));
    map.insert("payload".into(), payload);
    Value::Object(map)
}

fn error_envelope(session_id: Option<&str>, code: &str, message: &str) -> Value {
    envelope(
        "error",
        session_id,
        json!({ "code": code, "message": message }),
    )
}

// ---------------------------------------------------------------------------
// Injected boundaries
// ---------------------------------------------------------------------------

/// Identity resolved from a token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WsIdentity {
    pub user_id: String,
    pub session_id: Option<String>,
    /// Absolute Unix expiration time in seconds; verifiers must supply a trusted value.
    pub expires_at: u64,
}

/// Token verification boundary (TS: `tokenService.verify`, a JWT check).
pub trait TokenVerifier: Send + Sync + 'static {
    fn verify(&self, token: &str) -> Result<WsIdentity, String>;
}

/// Token -> identity table. Real logic, used by embeddings/tests that do not
/// mint JWTs.
#[derive(Default)]
pub struct StaticTokenVerifier {
    tokens: HashMap<String, WsIdentity>,
}

impl StaticTokenVerifier {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_token(mut self, token: impl Into<String>, identity: WsIdentity) -> Self {
        self.tokens.insert(token.into(), identity);
        self
    }

    pub fn insert(&mut self, token: impl Into<String>, identity: WsIdentity) {
        self.tokens.insert(token.into(), identity);
    }
}

/// Verifier used when an embedder injects none: every token is rejected, exactly
/// like a gateway with an empty token store.
#[derive(Debug, Default, Clone, Copy)]
pub struct DenyAllTokens;

impl TokenVerifier for DenyAllTokens {
    fn verify(&self, _token: &str) -> Result<WsIdentity, String> {
        Err("invalid token".into())
    }
}

impl TokenVerifier for StaticTokenVerifier {
    fn verify(&self, token: &str) -> Result<WsIdentity, String> {
        self.tokens
            .get(token)
            .cloned()
            .ok_or_else(|| "invalid token".into())
    }
}

/// Synchronous, non-blocking authority consulted at binding, enqueue and dequeue.
/// Errors deny access. Resource keys are opaque and must be resolved by the
/// implementation against trusted canonical resource records.
pub trait WsAuthorizer: Send + Sync + 'static {
    fn can_access_session(&self, user_id: &str, session_id: &str) -> Result<bool, String>;
    fn can_access_resource(&self, user_id: &str, resource_key: &str) -> Result<bool, String>;
    /// Resolve this exact terminal ID in the trusted registry and check current ownership.
    fn can_access_terminal(&self, _user_id: &str, _terminal_id: &str) -> Result<bool, String> {
        Ok(false)
    }
}

#[derive(Clone)]
enum DeliveryScope {
    NodeUpdate {
        request_id: uuid::Uuid,
        generation: u64,
    },
    FilesystemRead {
        request_id: uuid::Uuid,
        generation: u64,
    },
    RemoteOp {
        request_id: uuid::Uuid,
        generation: u64,
    },
    Unscoped {
        generation: u64,
        requires_auth: bool,
    },
    OwnerSessions {
        user_id: String,
        session_ids: Vec<String>,
        generation: u64,
    },
    ConsentSessions {
        user_id: String,
        session_ids: Vec<String>,
        generation: u64,
    },
    Session {
        user_id: String,
        session_id: String,
        generation: u64,
    },
    FilesystemWatch {
        user_id: String,
        session_id: String,
        generation: u64,
    },
    Terminal {
        user_id: String,
        terminal_id: String,
        generation: u64,
    },
    ProjectActivity {
        user_id: String,
        project_id: String,
        generation: u64,
    },
    Resource {
        user_id: String,
        key: String,
        generation: u64,
    },
}

struct OutboundMessage {
    value: Value,
    scope: DeliveryScope,
}

/// Future returned by [`TerminalOpDispatcher::dispatch`].
pub type OpFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;

/// Node message transport boundary (TS: `messenger.request` to the node
/// registry). Implementations own process/socket plumbing.
pub trait TerminalOpDispatcher: Send + Sync + 'static {
    fn dispatch<'a>(
        &'a self,
        node_id: &'a str,
        op: &str,
        args: Value,
        timeout: Duration,
    ) -> OpFuture<'a>;
}

/// Dispatcher used when the embedder injects none.
#[derive(Debug, Default, Clone, Copy)]
pub struct OfflineNodes;

impl TerminalOpDispatcher for OfflineNodes {
    fn dispatch<'a>(
        &'a self,
        node_id: &'a str,
        _op: &str,
        _args: Value,
        _timeout: Duration,
    ) -> OpFuture<'a> {
        Box::pin(async move { Err(format!("node {node_id} is not connected")) })
    }
}

/// Future returned by [`WsControlPlane::proxy_terminal_op`].
pub type TerminalOpFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;

/// What surfaces need from the hub (`WsControlPlane` in `ws.ts`).
pub trait WsControlPlane: Send + Sync {
    /// Only the connection to which the terminal was originally bound can
    /// produce output or announce its exit.
    fn accepts_terminal_source(&self, _client: &str) -> bool {
        false
    }

    /// Round-trip a terminal op to a node and await its result.
    fn proxy_terminal_op<'a>(
        &'a self,
        node_id: &'a str,
        op: &'a str,
        args: Value,
        timeout: Duration,
    ) -> TerminalOpFuture<'a>;

    /// Fire-and-forget terminal op (`input`, `resize`).
    fn send_terminal_op(&self, node_id: &str, op: &str, args: Value) -> Result<(), String>;
}

// ---------------------------------------------------------------------------
// Hub
// ---------------------------------------------------------------------------

/// Authoritative user-existence check used to admit and keep WebSocket identities.
///
/// Implemented by the database-backed [`crate::ws_user_authority::WsUserAuthority`]
/// and by test doubles. Implementations must fail closed: errors, timeouts and
/// overload all report `false`.
pub trait WsUserAuthorityCheck: Send + Sync {
    fn user_exists<'a>(
        &'a self,
        user_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
}

impl WsUserAuthorityCheck for crate::ws_user_authority::WsUserAuthority {
    fn user_exists<'a>(
        &'a self,
        user_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            crate::ws_user_authority::WsUserAuthority::user_exists(self, user_id).await
        })
    }
}

/// Hub configuration.
#[derive(Clone)]
pub struct WsHubConfig {
    /// Upgrade path served by the hub (`/ws`).
    pub path: String,
    pub heartbeat_interval: Duration,
    pub heartbeat_timeout: Duration,
    pub handshake_timeout: Duration,
    pub max_message_bytes: usize,
    pub outbound_capacity: usize,
    pub terminal_op_timeout: Duration,
    pub token_verifier: Arc<dyn TokenVerifier>,
    pub dispatcher: Arc<dyn TerminalOpDispatcher>,
    pub authorizer: Option<Arc<dyn WsAuthorizer>>,
    /// Database-backed existence check for authenticated users.
    ///
    /// When set, every authentication attempt and every protected message is
    /// revalidated against the shared runtime database; lookups that time out,
    /// fail, or report a missing user deny, and public denials keep the
    /// existing wording. When unset the hub stays in-memory only.
    pub user_authority: Option<Arc<dyn WsUserAuthorityCheck>>,
    pub questions: Option<crate::services::input_requests::UserQuestionService>,
    /// Pending consent snapshots; decisions remain separately controlled.
    pub pending_consents: Option<crate::security::consent_manager::ConsentManager>,
    pub session_authority: Option<Arc<crate::ws_user_authority::WsUserAuthority>>,
    /// Replays the current preview to a newly bound browser subscription.
    pub preview_routes: Option<std::sync::Weak<crate::routes::preview::PreviewRoutes>>,
    pub queued_chat: Option<std::sync::Weak<crate::routes::chat::ChatRoutes>>,
    /// Synchronizes active ACP sessions and ACP MCP grants when `ui.state` updates
    /// `chat.providerRuntimeMode` (`"full-access"` or `"supervised"`).
    pub runtime_mode_sync:
        Option<Arc<dyn Fn(&str, crate::providers::contracts::RuntimeMode) + Send + Sync>>,
    /// Decides pending consent requests for `consent.approve` / `consent.reject`.
    /// When unset the messages are ignored, like the reference without a callback.
    pub consent: Option<Arc<dyn WsConsentControl>>,
    /// Drives attached terminals for `terminal.input` / `terminal.resize`. When unset the
    /// messages are ignored.
    pub terminals: Option<Arc<dyn WsTerminalControl>>,
    /// Subscribes `terminal.subscribe` clients and replays buffered output in order with
    /// live output. When unset the client is subscribed without a replay.
    pub terminal_replay: Option<Arc<dyn WsTerminalReplay>>,
    pub surfaces: Option<crate::surfaces::registry::SurfaceRegistry>,
    /// Serves `nodes.list` / `nodes.get` / `nodes.update-permissions` / `nodes.forget`. When
    /// unset the reads are ignored and the two mutations are denied, as the reference does
    /// without `canAccessNode`.
    pub nodes: Option<Arc<dyn WsNodeControl>>,
    /// Told `(userId, state)` after `notification.read` cleared a completion notification,
    /// like the reference's `onChatNotificationRead` (mobile push dismissal).
    pub chat_notification_read: Option<Arc<dyn Fn(String, Value) + Send + Sync>>,
    /// Per-chat waiting state for the `root:/session-wait` snapshot. When unset the
    /// subscription sends nothing.
    pub session_waits: Option<crate::runtime::session_waits_host::SessionWaits>,
    /// Screen-share sessions shared with the REST routes (`ws.ts` `screenShareSessionLookup`).
    /// When unset, screen-share signaling and stop requests are ignored.
    pub screen_shares: Option<ScreenShares>,
    pub screen_control: Option<Arc<dyn crate::routes::screen_share::ScreenShareControlPort>>,
    /// Legacy browser Messenger RPC bridge (`ws.ts` `messenger.register` / `messenger.result`).
    pub messenger: Option<Arc<crate::services::messenger_bridge::MessengerBridge>>,
    /// Gateway-native single-client UI/TUI control hub.
    pub ui_control: Option<Arc<crate::runtime::ui_control::UiControlHub>>,
}

/// The screen-share domain state the REST routes and the socket share.
pub type ScreenShares = Arc<std::sync::Mutex<crate::services::screen_share::ScreenShareService>>;

/// Terminal input over the socket. Implementations must refuse terminals the user does
/// not own; a refusal is an `Err` and produces no wire response.
pub trait WsTerminalControl: Send + Sync {
    /// Blocking; call off the runtime.
    fn write(&self, user_id: &str, terminal_id: &str, data: &str) -> Result<(), String>;
    fn resize(&self, user_id: &str, terminal_id: &str, cols: u16, rows: u16) -> Result<(), String>;
}

/// Output range a `terminal.subscribe` asks to replay, as the reference validates it: a
/// non-negative start, and an end that is not before the start. Offsets are the terminal's
/// stream cursors, the same values live `terminal.output` chunks report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerminalReplayRange {
    pub offset: Option<u64>,
    pub end: Option<u64>,
}

impl TerminalReplayRange {
    pub(crate) fn from_message(message: &Value) -> Self {
        let number = |key: &str| {
            message
                .get(key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
        };
        let offset = number("outputOffset").filter(|value| *value >= 0.0);
        let end = number("outputEndOffset").filter(|value| *value >= offset.unwrap_or(0.0));
        Self {
            offset: offset.map(|value| value.trunc() as u64),
            end: end.map(|value| value.trunc() as u64),
        }
    }
}

/// Multi-viewer options negotiated on `terminal.subscribe`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerminalViewerOptions {
    /// Observe-only viewers never claim `SIZE_CONTROL` and cannot resize the PTY.
    pub observe_only: bool,
    /// Opt into bounded per-viewer credit flow control (`terminal.credit`).
    pub flow_control: bool,
    /// Optional initial credit window in bytes (default 256 KiB when `flow_control` is true).
    pub credit_bytes: Option<u32>,
}

impl TerminalViewerOptions {
    pub(crate) fn from_message(message: &Value) -> Self {
        Self {
            observe_only: message.get("observeOnly") == Some(&Value::Bool(true)),
            flow_control: message.get("flowControl") == Some(&Value::Bool(true)),
            credit_bytes: message
                .get("creditBytes")
                .and_then(Value::as_u64)
                .map(|v| v.min(u64::from(u32::MAX)) as u32),
        }
    }
}

/// Terminal subscription with buffered-output replay and optional multi-viewer arbitration.
pub trait WsTerminalReplay: Send + Sync {
    /// Returns whether the subscription was admitted.
    fn subscribe(
        &self,
        hub: &WsHub,
        client_id: &str,
        terminal_id: &str,
        range: TerminalReplayRange,
        acknowledgement: Value,
    ) -> bool;

    fn subscribe_with_options(
        &self,
        hub: &WsHub,
        client_id: &str,
        terminal_id: &str,
        range: TerminalReplayRange,
        _options: TerminalViewerOptions,
        acknowledgement: Value,
    ) -> bool {
        self.subscribe(hub, client_id, terminal_id, range, acknowledgement)
    }

    fn unsubscribe_viewer(&self, _hub: &WsHub, _client_id: &str, _terminal_id: &str) {}
    fn disconnect_viewer(&self, _hub: &WsHub, _client_id: &str) {}
    /// Returns an optional preferred size to apply if this human input transferred `SIZE_CONTROL`.
    fn note_input(
        &self,
        _hub: &WsHub,
        _client_id: &str,
        _terminal_id: &str,
        _automatic: bool,
    ) -> Option<(u16, u16)> {
        None
    }
    /// Returns `true` when this viewer currently owns `SIZE_CONTROL` and may resize the PTY.
    fn arbitrate_resize(&self, _client_id: &str, _terminal_id: &str, _cols: u16, _rows: u16) -> bool {
        true
    }
    /// Explicit size-leadership claim (`terminal.claim-size`).
    fn claim_size(
        &self,
        _hub: &WsHub,
        _client_id: &str,
        _terminal_id: &str,
        size: Option<(u16, u16)>,
    ) -> Option<(u16, u16)> {
        size
    }
    /// Replenish flow-control credits for a slow viewer (`terminal.credit`).
    fn add_credit(&self, _hub: &WsHub, _client_id: &str, _terminal_id: &str, _bytes: u32) {}
}

/// Consent decisions made over the socket. Implementations must refuse requests the
/// user does not own, mirroring the reference `canAccessConsent` gate.
pub trait WsConsentControl: Send + Sync {
    /// Returns whether a pending request was decided. Blocking; call off the runtime.
    fn decide(
        &self,
        user: &str,
        request_id: &str,
        approve: bool,
        reason: Option<String>,
    ) -> Result<bool, String>;
}

/// What `nodes.forget` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeForget {
    Forgotten,
    /// The node is connected; it has to disconnect before it can be forgotten.
    Online,
    NotFound,
}

pub struct NodeUpdateTarget {
    pub client_id: String,
    pub version: String,
}

pub enum NodeUpdateError {
    Unavailable,
    Permission,
    StaleRelease,
    Busy,
    Disconnected,
    Timeout,
    InvalidResponse,
    Remote(String),
}

impl NodeUpdateError {
    pub(crate) fn status(&self) -> u16 {
        match self {
            Self::Unavailable | Self::StaleRelease | Self::Busy => 409,
            Self::Permission => 403,
            Self::Remote(message) if message.starts_with("permission_denied") => 403,
            Self::Remote(message) if message.contains("unavailable") => 409,
            _ => 502,
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Unavailable => "Node is unavailable or does not support updates",
            Self::Permission => "permission_denied: update permission is not granted",
            Self::StaleRelease => "Update is no longer the latest newer release; check again",
            Self::Busy => "Another node update is pending or the gateway is busy",
            Self::Disconnected => {
                "Update status is unknown: node disconnected. Check the node version before retrying."
            }
            Self::Timeout => {
                "Update status is unknown: request timed out. Check the node version before retrying."
            }
            Self::InvalidResponse => {
                "Update status is unknown: invalid node response. Check the node version before retrying."
            }
            Self::Remote(message) => message,
        }
    }
}

pub struct NodeRegistrationAuthority {
    pub(crate) user_id: String,
    pub(crate) expires_at: u64,
    pub(crate) credential: Option<String>,
}

pub(crate) type ProviderDispatchCheck = Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>;
pub(crate) type ProviderEventCallback = Arc<dyn Fn(&str, &Value) + Send + Sync>;

pub(crate) struct ProviderEventListenerGuard {
    hub: std::sync::Weak<WsHub>,
    key: (String, String, uuid::Uuid),
}

impl Drop for ProviderEventListenerGuard {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade() {
            let mut inner = hub.inner.lock().unwrap_or_else(|error| error.into_inner());
            inner.provider_event_listeners.remove(&self.key);
        }
    }
}

#[derive(Default)]
pub struct RemoteProviderEventResult {
    pub(crate) thread_events: Vec<(&'static str, Value)>,
    pub(crate) stop_failed_worker: Option<ProviderDispatchCheck>,
}

/// Node registration and capability grants over the socket. Run methods that consult the database
/// off the runtime.
pub trait WsNodeControl: Send + Sync {
    /// Validate and persist on the database lane, then publish before the next mutation on that lane.
    fn register_paired(
        &self,
        authority: NodeRegistrationAuthority,
        node: UpsertNodeInput,
        require_registered_socket: bool,
        publish: Box<dyn FnOnce(UpsertNodeInput, Option<String>) -> bool + Send>,
    ) -> Result<bool, &'static str>;
    /// In-memory registry operations. They must never wait on the database lane.
    fn publish_paired(
        &self,
        node: UpsertNodeInput,
        filesystem: Option<FilesystemRegistration>,
    ) -> Option<NodeState>;
    fn paired_node(&self, node_id: &str, client_id: &str) -> Option<NodeState>;
    fn live_registry_snapshot(
        &self,
    ) -> Option<crate::services::node_state_manager::NodeRegistrySnapshot> {
        None
    }
    fn disconnect_client(&self, client_id: &str) -> Vec<(NodeState, Option<String>)>;
    fn update_target(
        &self,
        user_id: String,
        node_id: String,
    ) -> BoxFuture<'_, Result<NodeUpdateTarget, NodeUpdateError>>;
    fn filesystem_target(
        &self,
        user_id: String,
        node_id: String,
    ) -> BoxFuture<'_, Result<String, FilesystemRequestError>>;
    fn capability_target(
        &self,
        _user_id: String,
        _node_id: String,
        _capability: NodeCapability,
    ) -> BoxFuture<'_, Result<String, FilesystemRequestError>> {
        Box::pin(async { Err(FilesystemRequestError::Unavailable) })
    }
    fn node_target(
        &self,
        _user_id: String,
        _node_id: String,
    ) -> BoxFuture<'_, Result<String, FilesystemRequestError>> {
        Box::pin(async { Err(FilesystemRequestError::Unavailable) })
    }
    fn persist_remote_provider_events(
        &self,
        _client_id: String,
        _credential: String,
        _identity: node_credentials::NodeIdentity,
        _session_id: String,
        _event: Value,
    ) -> BoxFuture<'_, RemoteProviderEventResult> {
        Box::pin(async { RemoteProviderEventResult::default() })
    }
    /// Registry-only lookup that can run under the hub mutex.
    fn is_registered_socket(&self, node_id: &str, client_id: &str) -> bool;
    /// Mirrors the reference `canAccessNode`: the gateway belongs to its owner, any other node to
    /// the owner of its credential. A failed lookup denies.
    fn can_access(&self, user: &str, node_id: &str) -> bool;
    /// Persisted nodes with their grants, overlaid with the live registry, in the reference order.
    fn snapshot(&self) -> Result<Vec<Value>, String>;
    /// Persists grants. The caller has already rejected unknown capabilities.
    fn update_permissions(
        &self,
        node_id: &str,
        grants: &Map<String, Value>,
        on_revoked: Box<dyn FnMut(NodeCapability) + Send>,
    ) -> Result<(), String>;
    fn forget(&self, node_id: &str) -> Result<NodeForget, String>;
    /// `ws.ts` `permissionDeniedError`: `None` when the node holds the grant, otherwise the
    /// denial text after it has been logged. Blocking; call off the runtime. Without a
    /// permission store nothing is granted.
    fn permission_denied(&self, node_id: &str, capability: NodeCapability) -> Option<String> {
        Some(format!(
            "permission_denied: node {node_id} not granted {}",
            capability.as_str()
        ))
    }
}

impl std::fmt::Debug for WsHubConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WsHubConfig")
            .field("path", &self.path)
            .field("heartbeat_interval", &self.heartbeat_interval)
            .field("heartbeat_timeout", &self.heartbeat_timeout)
            .field("max_message_bytes", &self.max_message_bytes)
            .field("outbound_capacity", &self.outbound_capacity)
            .finish_non_exhaustive()
    }
}

impl Default for WsHubConfig {
    fn default() -> Self {
        Self {
            path: "/ws".into(),
            heartbeat_interval: DEFAULT_HEARTBEAT_INTERVAL,
            heartbeat_timeout: DEFAULT_HEARTBEAT_TIMEOUT,
            handshake_timeout: DEFAULT_HANDSHAKE_TIMEOUT,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            outbound_capacity: DEFAULT_OUTBOUND_CAPACITY,
            terminal_op_timeout: DEFAULT_TERMINAL_OP_TIMEOUT,
            token_verifier: Arc::new(DenyAllTokens),
            dispatcher: Arc::new(OfflineNodes),
            authorizer: None,
            user_authority: None,
            questions: None,
            pending_consents: None,
            session_authority: None,
            preview_routes: None,
            queued_chat: None,
            runtime_mode_sync: None,
            consent: None,
            terminals: None,
            terminal_replay: None,
            surfaces: None,
            nodes: None,
            chat_notification_read: None,
            session_waits: None,
            screen_shares: None,
            screen_control: None,
            messenger: None,
            ui_control: None,
        }
    }
}

struct ClientEntry {
    node: Option<(String, crate::services::node_credentials::NodeIdentity)>,
    /// Incremented on a terminal grant loss or replacement of this node's
    /// registered socket. Old surface workers cannot resume after regrant.
    terminal_grant: tokio::sync::watch::Sender<()>,
    device_epochs: std::collections::BTreeMap<NodeCapability, u64>,
    id: String,
    /// The app the socket belongs to (`?surface=`), as `ws.ts` `parseClientSurface` reads it.
    surface: &'static str,
    user_id: Option<String>,
    session_id: Option<String>,
    /// Device named by the last accepted `subscribe` (`ws.ts` `client.deviceId`). Screen-share
    /// signaling is addressed to it; any identity change clears it.
    device_id: Option<String>,
    authenticated: bool,
    expires_at: u64,
    subscriptions: HashSet<String>,
    terminals: HashSet<String>,
    generation: u64,
    identity_generation: u64,
    outbound: mpsc::Sender<OutboundMessage>,
    disconnect: Option<oneshot::Sender<()>>,
    dropped: u64,
    #[allow(dead_code, reason = "Staged migration code has no runtime caller yet")]
    connected_at: Instant,
}

/// A client ID can be reused. A later login on the same socket also
/// invalidates an outstanding lookup.
struct SocketVersion {
    generation: u64,
    sender: mpsc::Sender<OutboundMessage>,
}

impl SocketVersion {
    fn matches(&self, client: &ClientEntry) -> bool {
        client.generation == self.generation && client.outbound.same_channel(&self.sender)
    }
}

impl ClientEntry {
    fn version(&self) -> SocketVersion {
        SocketVersion {
            generation: self.generation,
            sender: self.outbound.clone(),
        }
    }

    fn reset_login(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.identity_generation = self.generation;
        self.node = None;
        self.authenticated = false;
        self.expires_at = 0;
        self.user_id = None;
        self.session_id = None;
        self.device_id = None;
        self.subscriptions.clear();
        self.terminals.clear();
    }
}

enum Login {
    Admitted(String),
    Denied(Option<String>),
    Superseded,
}

/// Snapshot of one connected client (for tests/diagnostics).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WsClientSnapshot {
    pub id: String,
    pub user_id: Option<String>,
    pub session_id: Option<String>,
    pub authenticated: bool,
    pub subscriptions: Vec<String>,
    pub dropped: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct PairedNodeSocket {
    node_id: String,
    user_id: String,
    client_id: String,
    generation: u64,
}

struct PendingNodeUpdate {
    socket: PairedNodeSocket,
    reply: oneshot::Sender<Result<Value, NodeUpdateError>>,
}

struct NodeUpdateGuard<'a> {
    hub: &'a WsHub,
    request_id: uuid::Uuid,
}

impl Drop for NodeUpdateGuard<'_> {
    fn drop(&mut self) {
        let mut inner = self.hub.inner.lock().expect("hub state");
        inner.node_updates.remove(&self.request_id);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingPairedSteer {
    pub owner: String,
    pub node: String,
    pub thread_id: String,
    pub provider_session: String,
    pub message: String,
    pub summary: String,
    pub payload: serde_json::Value,
}

#[derive(Default)]
struct HubInner {
    clients: HashMap<String, ClientEntry>,
    node_updates: HashMap<uuid::Uuid, PendingNodeUpdate>,
    filesystem_reads: HashMap<uuid::Uuid, PendingFilesystemRead>,
    remote_ops: HashMap<uuid::Uuid, PendingRemoteOp>,
    remote_background: HashMap<uuid::Uuid, remote_ops::WatchedCommand>,
    architecture_renders: HashMap<String, (String, oneshot::Sender<Result<(), String>>)>,
    pending_paired_steers: HashMap<String, Vec<PendingPairedSteer>>,
    provider_event_listeners: HashMap<(String, String, uuid::Uuid), ProviderEventCallback>,
    stopped: bool,
}

/// A delivery callback scoped to the owner and connection that subscribed.
struct OwnerSnapshot<F> {
    owner: String,
    session_id: Option<String>,
    enqueue: F,
}

/// The gateway websocket hub.
pub struct WsHub {
    config: WsHubConfig,
    inner: Mutex<HubInner>,
    shutdown: broadcast::Sender<String>,
    /// Session IDs only. Subscribers reauthorize before fetching any values.
    pub(crate) chat_selection_changes: broadcast::Sender<String>,
    attachment_reads: tokio::sync::Semaphore,
    pub(crate) consent_order: tokio::sync::Mutex<()>,
    next_client_id: AtomicU64,
    ui_control: Arc<crate::runtime::ui_control::UiControlHub>,
}

impl std::fmt::Debug for WsHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WsHub")
            .field("config", &self.config)
            .field("clients", &self.client_count())
            .finish()
    }
}

impl WsHub {
    /// Queue one intervention message for an active paired provider turn. The
    /// paired turn drains one message after each completed turn on the same
    /// session, matching the intervention registry's per-thread FIFO queue.
    pub(crate) fn queue_paired_steer(&self, steer: PendingPairedSteer) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let queue = inner
            .pending_paired_steers
            .entry(steer.thread_id.clone())
            .or_default();
        queue.push(steer);
        queue.len()
    }

    pub(crate) fn take_paired_steer(
        &self,
        owner: &str,
        node: &str,
        thread_id: &str,
        provider_session: &str,
    ) -> Option<PendingPairedSteer> {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let queue = inner.pending_paired_steers.get_mut(thread_id)?;
        let index = queue.iter().position(|steer| {
            steer.owner == owner && steer.node == node && steer.provider_session == provider_session
        })?;
        let steer = queue.remove(index);
        if queue.is_empty() {
            inner.pending_paired_steers.remove(thread_id);
        }
        Some(steer)
    }

    pub(crate) fn clear_paired_session_steers(
        &self,
        owner: &str,
        node: &str,
        thread_id: &str,
        provider_session: &str,
    ) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let Some(queue) = inner.pending_paired_steers.get_mut(thread_id) else {
            return;
        };
        queue.retain(|steer| {
            steer.owner != owner || steer.node != node || steer.provider_session != provider_session
        });
        if queue.is_empty() {
            inner.pending_paired_steers.remove(thread_id);
        }
    }

    pub(crate) fn clear_paired_steers(&self, thread_id: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.pending_paired_steers.remove(thread_id);
    }

    #[cfg(test)]
    pub(crate) fn pending_paired_steer_count(&self, thread_id: &str) -> usize {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner
            .pending_paired_steers
            .get(thread_id)
            .map(Vec::len)
            .unwrap_or(0)
    }

    pub(crate) fn register_provider_event_listener(
        self: &Arc<Self>,
        owner: &str,
        node: &str,
        callback: ProviderEventCallback,
    ) -> ProviderEventListenerGuard {
        let key = (owner.to_owned(), node.to_owned(), uuid::Uuid::new_v4());
        self.inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .provider_event_listeners
            .insert(key.clone(), callback);
        ProviderEventListenerGuard {
            hub: Arc::downgrade(self),
            key,
        }
    }

    pub(crate) fn deliver_provider_event(
        &self,
        owner: &str,
        node: &str,
        session_id: &str,
        event: &Value,
    ) {
        let callbacks: Vec<ProviderEventCallback> = {
            let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            inner
                .provider_event_listeners
                .iter()
                .filter(|((tap_owner, tap_node, _), _)| tap_owner == owner && tap_node == node)
                .map(|(_, callback)| callback.clone())
                .collect()
        };
        for callback in callbacks {
            callback(session_id, event);
        }
    }

    pub fn new(config: WsHubConfig) -> Self {
        let (shutdown, _) = broadcast::channel(16);
        let ui_control = config
            .ui_control
            .clone()
            .unwrap_or_else(|| Arc::new(crate::runtime::ui_control::UiControlHub::new()));
        Self {
            config,
            inner: Mutex::new(HubInner::default()),
            shutdown,
            chat_selection_changes: broadcast::channel(64).0,
            attachment_reads: tokio::sync::Semaphore::new(
                filesystem_requests::MAX_ATTACHMENT_READS,
            ),
            consent_order: tokio::sync::Mutex::new(()),
            next_client_id: AtomicU64::new(1),
            ui_control,
        }
    }

    pub fn ui_control(&self) -> &Arc<crate::runtime::ui_control::UiControlHub> {
        &self.ui_control
    }

    pub fn config(&self) -> &WsHubConfig {
        &self.config
    }

    pub fn client_count(&self) -> usize {
        self.inner.lock().expect("hub state").clients.len()
    }

    pub fn is_stopped(&self) -> bool {
        self.inner.lock().expect("hub state").stopped
    }

    /// Sorted client snapshots.
    pub fn clients(&self) -> Vec<WsClientSnapshot> {
        let inner = self.inner.lock().expect("hub state");
        let mut clients: Vec<WsClientSnapshot> = inner
            .clients
            .values()
            .map(|client| {
                let mut subscriptions: Vec<String> = client.subscriptions.iter().cloned().collect();
                subscriptions.sort();
                WsClientSnapshot {
                    id: client.id.clone(),
                    user_id: client.user_id.clone(),
                    session_id: client.session_id.clone(),
                    authenticated: client.authenticated,
                    subscriptions,
                    dropped: client.dropped,
                }
            })
            .collect();
        clients.sort_by(|left, right| left.id.cmp(&right.id));
        clients
    }

    fn expiry_current(expires_at: u64) -> bool {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .is_ok_and(|now| now.as_secs() < expires_at)
    }

    fn identity_current(identity: &WsIdentity) -> bool {
        !identity.user_id.is_empty() && Self::expiry_current(identity.expires_at)
    }

    fn credential_current(client: &ClientEntry) -> bool {
        client.authenticated && Self::expiry_current(client.expires_at)
    }

    // A database lookup must never hold the hub mutex. Recheck the exact
    // connection and authentication generation after awaiting it so an old
    // answer cannot authorize a replacement or reauthenticated client.
    async fn current_user_with<F, Fut>(&self, client_id: &str, lookup: F) -> bool
    where
        F: FnOnce(String) -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let (user_id, generation, sender) = {
            let inner = self.inner.lock().expect("hub state");
            let Some(client) = inner
                .clients
                .get(client_id)
                .filter(|c| Self::credential_current(c))
            else {
                return false;
            };
            let Some(user_id) = client.user_id.clone().filter(|id| !id.is_empty()) else {
                return false;
            };
            (user_id, client.generation, client.outbound.clone())
        };
        if !lookup(user_id.clone()).await {
            return false;
        }
        let inner = self.inner.lock().expect("hub state");
        inner.clients.get(client_id).is_some_and(|client| {
            Self::credential_current(client)
                && client.user_id.as_deref() == Some(user_id.as_str())
                && client.generation == generation
                && client.outbound.same_channel(&sender)
        })
    }

    async fn current_user(&self, client_id: &str, authority: &dyn WsUserAuthorityCheck) -> bool {
        self.current_user_with(client_id, |user_id| async move {
            authority.user_exists(&user_id).await
        })
        .await
    }

    pub fn has_authority(&self, client_id: &str) -> bool {
        self.inner
            .lock()
            .expect("hub state")
            .clients
            .get(client_id)
            .map(Self::credential_current)
            .unwrap_or(false)
    }

    /// Admit a preview URL refresh only while the owner has a live socket bound to the chat.
    /// Preview publications still use the ordinary owner-scoped fan-out.
    pub async fn has_session_subscriber(&self, user_id: &str, session_id: &str) -> bool {
        let Some(authority) = &self.config.session_authority else {
            return false;
        };
        let candidates: Vec<_> = {
            let inner = self.inner.lock().expect("hub state");
            inner
                .clients
                .values()
                .filter(|client| {
                    client.node.is_none()
                        && !client.outbound.is_closed()
                        && Self::credential_current(client)
                        && client.user_id.as_deref() == Some(user_id)
                        && client.session_id.as_deref() == Some(session_id)
                })
                .map(|client| {
                    (
                        client.id.clone(),
                        client.outbound.clone(),
                        DeliveryScope::Session {
                            user_id: user_id.to_owned(),
                            session_id: session_id.to_owned(),
                            generation: client.generation,
                        },
                    )
                })
                .collect()
        };
        if candidates.is_empty() || !authority.can_access_chat(user_id, session_id).await {
            return false;
        }
        candidates.into_iter().any(|(id, sender, scope)| {
            if !self.authorized(&scope) {
                return false;
            }
            // The lookup can outlive a disconnect, session switch or reauthentication.
            let inner = self.inner.lock().expect("hub state");
            inner.clients.get(&id).is_some_and(|client| {
                client.node.is_none()
                    && !client.outbound.is_closed()
                    && client.outbound.same_channel(&sender)
                    && Self::matches_scope(client, &scope)
            })
        })
    }

    pub fn subscriptions(&self, client_id: &str) -> Vec<String> {
        let inner = self.inner.lock().expect("hub state");
        let mut list: Vec<String> = inner
            .clients
            .get(client_id)
            .map(|client| client.subscriptions.iter().cloned().collect())
            .unwrap_or_default();
        list.sort();
        list
    }

    /// Directly enqueue an envelope for one client. Slow consumers are
    /// terminated once their bounded queue overflows (backpressure).
    fn send_to_client(&self, client_id: &str, envelope: Value) -> bool {
        let mut inner = self.inner.lock().expect("hub state");
        let Some(client) = inner.clients.get_mut(client_id) else {
            return false;
        };
        let scope = DeliveryScope::Unscoped {
            generation: client.generation,
            requires_auth: client.authenticated,
        };
        Self::enqueue_client(&mut inner, client_id, envelope, scope)
    }

    /// Pin owner and connection generation before scheduling a database read.
    fn owner_snapshot(
        self: &Arc<Self>,
        client_id: &str,
    ) -> Option<OwnerSnapshot<impl FnOnce(Value) + Clone + Send + 'static + use<>>> {
        let (owner, generation, session_id) = {
            let inner = self.inner.lock().expect("hub state");
            let client = inner
                .clients
                .get(client_id)
                .filter(|client| Self::credential_current(client) && client.node.is_none())?;
            let owner = client.user_id.clone()?;
            (owner, client.generation, client.session_id.clone())
        };
        let scope = DeliveryScope::OwnerSessions {
            user_id: owner.clone(),
            session_ids: Vec::new(),
            generation,
        };
        let enqueue = {
            let hub = Arc::downgrade(self);
            let client_id = client_id.to_owned();
            move |message| {
                let Some(hub) = hub.upgrade() else { return };
                let mut inner = hub.inner.lock().expect("hub state");
                if inner.clients.get(&client_id).is_some_and(|client| {
                    client.node.is_none() && Self::matches_scope(client, &scope)
                }) {
                    Self::enqueue_client(&mut inner, &client_id, message, scope);
                }
            }
        };
        Some(OwnerSnapshot {
            owner,
            session_id,
            enqueue,
        })
    }

    async fn send_agent_control_snapshot(self: &Arc<Self>, client_id: &str) {
        if let Some(authority) = &self.config.session_authority
            && let Some(OwnerSnapshot { owner, enqueue, .. }) = self.owner_snapshot(client_id)
        {
            authority
                .publish_agent_control_snapshot(owner, move |state| {
                    enqueue(envelope("agent.halted", Some(""), json!(state)));
                })
                .await;
        }
    }

    async fn send_thread_registry_snapshot(self: &Arc<Self>, client_id: &str) {
        let Some(OwnerSnapshot {
            owner,
            session_id,
            enqueue,
        }) = self.owner_snapshot(client_id)
        else {
            return;
        };
        if let Some(authority) = &self.config.session_authority {
            let publish = enqueue.clone();
            if authority
                .publish_thread_snapshot(owner, move |threads, has_more| {
                    publish(envelope(
                        "thread.updated",
                        Some(""),
                        json!({
                            "serverTime": now_iso8601(),
                            "hasMore": has_more,
                            "threads": threads,
                        }),
                    ));
                })
                .await
            {
                return;
            }
        }
        enqueue(error_message(
            Some(session_id.as_deref().unwrap_or("")),
            "Thread registry unavailable",
        ));
    }

    fn send_node_registry_snapshot(&self, client_id: &str) {
        let mut inner = self.inner.lock().expect("hub state");
        let Some(client) = inner
            .clients
            .get(client_id)
            .filter(|client| Self::credential_current(client) && client.node.is_none())
        else {
            return;
        };
        let scope = DeliveryScope::Unscoped {
            generation: client.generation,
            requires_auth: true,
        };
        // Serialize the snapshot with node registration and disconnect publication.
        let message = match self
            .config
            .nodes
            .as_ref()
            .and_then(|nodes| nodes.live_registry_snapshot())
        {
            Some(snapshot) => envelope("node.registry", Some(""), json!(snapshot)),
            None => error_envelope(Some(""), "NODES_UNAVAILABLE", "Node registry unavailable"),
        };
        Self::enqueue_client(&mut inner, client_id, message, scope);
    }

    fn user_connection(&self, client_id: &str) -> Option<(String, u64)> {
        let inner = self.inner.lock().expect("hub state");
        let client = inner.clients.get(client_id)?;
        if !Self::credential_current(client) || client.node.is_some() {
            return None;
        }
        Some((client.user_id.clone()?, client.generation))
    }

    async fn send_surface_registry_snapshot(&self, client_id: &str) {
        let Some((owner, generation)) = self.user_connection(client_id) else {
            return;
        };
        let Some(registry) = &self.config.surfaces else {
            self.send_to_client(
                client_id,
                error_envelope(
                    Some(""),
                    "SURFACES_UNAVAILABLE",
                    "Surface registry unavailable",
                ),
            );
            return;
        };
        let snapshot = tokio::time::timeout(Duration::from_secs(2), async {
            let mut surfaces = Vec::new();
            let mut session_ids = Vec::new();
            for (surface, recorded_owner) in registry.list_with_owners() {
                let session_id = match recorded_owner.as_deref() {
                    Some(user) if user == owner => None,
                    Some(_) => continue,
                    None => {
                        let (Some(session_id), Some(authority)) =
                            (surface.session_id(), &self.config.session_authority)
                        else {
                            continue;
                        };
                        if !authority.session_owned(&owner, &session_id).await {
                            continue;
                        }
                        Some(session_id)
                    }
                };
                if let Ok(snapshot) = surface.snapshot()
                    && registry
                        .surface_with_owner(surface.id())
                        .is_some_and(|(current, user)| {
                            Arc::ptr_eq(&current, &surface) && user == recorded_owner
                        })
                {
                    surfaces.push(snapshot);
                    if let Some(session_id) = session_id {
                        session_ids.push(session_id);
                    }
                }
            }
            (surfaces, session_ids)
        })
        .await;
        let Ok((surfaces, session_ids)) = snapshot else {
            return;
        };
        let message = envelope(
            "surface.registry",
            Some(""),
            json!({"serverTime": now_iso8601(), "surfaces": surfaces}),
        );
        if serde_json::to_vec(&message).map_or(true, |encoded| {
            encoded.len() > self.config.max_message_bytes
        }) {
            return;
        }
        let scope = DeliveryScope::OwnerSessions {
            user_id: owner,
            session_ids,
            generation,
        };
        let mut inner = self.inner.lock().expect("hub state");
        if inner
            .clients
            .get(client_id)
            .is_some_and(|client| Self::matches_scope(client, &scope))
        {
            Self::enqueue_client(&mut inner, client_id, message, scope);
        }
    }

    async fn send_streaming_snapshot(&self, client_id: &str) {
        let Some((owner, generation)) = self.user_connection(client_id) else {
            return;
        };
        let Some(chat) = self
            .config
            .queued_chat
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        else {
            self.send_to_client(
                client_id,
                error_envelope(
                    Some(""),
                    "CHAT_UNAVAILABLE",
                    "Streaming session registry unavailable",
                ),
            );
            return;
        };
        let Ok(Ok(sessions)) = tokio::time::timeout(
            Duration::from_secs(2),
            chat.owned_active_sessions(owner.clone()),
        )
        .await
        else {
            return;
        };
        chat.with_streaming_snapshot(&owner, sessions, |session_ids| {
            let scope = DeliveryScope::OwnerSessions {
                user_id: owner.clone(),
                session_ids: session_ids.clone(),
                generation,
            };
            let mut inner = self.inner.lock().expect("hub state");
            if inner
                .clients
                .get(client_id)
                .is_some_and(|client| Self::matches_scope(client, &scope))
            {
                Self::enqueue_client(
                    &mut inner,
                    client_id,
                    envelope(
                        "session.streaming-snapshot",
                        Some(""),
                        json!({"sessionIds": session_ids}),
                    ),
                    scope,
                );
            }
        });
    }

    async fn send_subscription_snapshots(&self, client_id: &str, session_id: &str) {
        let Some(authority) = &self.config.session_authority else {
            return;
        };
        let (scope, user_id) = {
            let inner = self.inner.lock().expect("hub state");
            let Some(client) = inner.clients.get(client_id) else {
                return;
            };
            let Some(user_id) = client.user_id.clone() else {
                return;
            };
            let scope = DeliveryScope::Session {
                user_id: user_id.clone(),
                session_id: session_id.into(),
                generation: client.generation,
            };
            if client.node.is_some() || !Self::matches_scope(client, &scope) {
                return;
            }
            (scope, user_id)
        };
        if let Some(snapshot) = authority
            .ui_state_snapshot(
                user_id.clone(),
                session_id.into(),
                self.config.max_message_bytes,
            )
            .await
        {
            let message = envelope("ui.full-state", Some(session_id), snapshot);
            self.enqueue_subscription_snapshot(client_id, message, scope.clone());
        }
        let Some(preview) = self
            .config
            .preview_routes
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        else {
            return;
        };
        if !self.may_deliver(client_id, &scope) {
            return;
        }
        if let Some(session) = preview
            .owned_session_snapshot(user_id, session_id.into())
            .await
        {
            let message = envelope(
                "preview.session",
                Some(session_id),
                json!({"session": session}),
            );
            self.enqueue_subscription_snapshot(client_id, message, scope);
        }
    }

    fn enqueue_subscription_snapshot(&self, client_id: &str, message: Value, scope: DeliveryScope) {
        if serde_json::to_vec(&message).map_or(true, |encoded| {
            encoded.len() > self.config.max_message_bytes
        }) {
            return;
        }
        let mut inner = self.inner.lock().expect("hub state");
        if inner
            .clients
            .get(client_id)
            .is_some_and(|client| Self::matches_scope(client, &scope))
        {
            Self::enqueue_client(&mut inner, client_id, message, scope);
        }
    }

    fn enqueue_client(
        inner: &mut HubInner,
        client_id: &str,
        value: Value,
        scope: DeliveryScope,
    ) -> bool {
        let Some(client) = inner.clients.get_mut(client_id) else {
            return false;
        };
        match client.outbound.try_send(OutboundMessage { value, scope }) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                client.dropped = client.dropped.saturating_add(1);
                inner.clients.remove(client_id);
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                inner.clients.remove(client_id);
                false
            }
        }
    }

    async fn node_update_target(
        &self,
        user: &str,
        node: &str,
    ) -> Result<NodeUpdateTarget, NodeUpdateError> {
        let nodes = self
            .config
            .nodes
            .as_ref()
            .ok_or(NodeUpdateError::Unavailable)?;
        nodes.update_target(user.to_owned(), node.to_owned()).await
    }

    pub(crate) async fn node_update_version(
        &self,
        user: &str,
        node: &str,
    ) -> Result<String, NodeUpdateError> {
        Ok(self.node_update_target(user, node).await?.version)
    }

    fn paired_socket_current(&self, inner: &HubInner, socket: &PairedNodeSocket) -> bool {
        !inner.stopped
            && inner.clients.get(&socket.client_id).is_some_and(|client| {
                Self::credential_current(client)
                    && client.generation == socket.generation
                    && client.node.as_ref().is_some_and(|(_, identity)| {
                        identity.user_id == socket.user_id && identity.node_id == socket.node_id
                    })
            })
            && self
                .config
                .nodes
                .as_ref()
                .is_some_and(|nodes| nodes.is_registered_socket(&socket.node_id, &socket.client_id))
    }

    pub(crate) async fn request_node_update(
        &self,
        user: &str,
        node: &str,
        version: &str,
    ) -> Result<(), NodeUpdateError> {
        let target = self.node_update_target(user, node).await?;
        if crate::routes::update::compare_versions(version, &target.version) <= 0.0 {
            return Err(NodeUpdateError::StaleRelease);
        }
        let client_id = target.client_id;
        let request_id = uuid::Uuid::new_v4();
        let (reply, result) = oneshot::channel();
        let _guard = {
            let mut inner = self.inner.lock().expect("hub state");
            let generation = inner
                .clients
                .get(&client_id)
                .ok_or(NodeUpdateError::Unavailable)?
                .generation;
            let socket = PairedNodeSocket {
                node_id: node.to_owned(),
                user_id: user.to_owned(),
                client_id: client_id.clone(),
                generation,
            };
            if !self.paired_socket_current(&inner, &socket) {
                return Err(NodeUpdateError::Unavailable);
            }
            if inner.node_updates.len() >= MAX_PENDING_NODE_UPDATES
                || inner
                    .node_updates
                    .values()
                    .any(|entry| entry.socket.node_id == node)
            {
                return Err(NodeUpdateError::Busy);
            }
            if !Self::enqueue_client(
                &mut inner,
                &client_id,
                envelope(
                    "node.update-request",
                    Some(""),
                    json!({"requestId": request_id.to_string(), "version": version}),
                ),
                DeliveryScope::NodeUpdate {
                    request_id,
                    generation,
                },
            ) {
                return Err(NodeUpdateError::Unavailable);
            }
            inner
                .node_updates
                .insert(request_id, PendingNodeUpdate { socket, reply });
            NodeUpdateGuard {
                hub: self,
                request_id,
            }
        };
        let result = tokio::time::timeout(NODE_UPDATE_TIMEOUT, result)
            .await
            .map_err(|_| NodeUpdateError::Timeout)?
            .map_err(|_| NodeUpdateError::Disconnected)??;
        if result.get("ok").and_then(Value::as_bool) != Some(true)
            || result.get("newVersion").and_then(Value::as_str) != Some(version)
        {
            return Err(NodeUpdateError::InvalidResponse);
        }
        Ok(())
    }

    fn finish_node_update(
        &self,
        client_id: &str,
        request_id: uuid::Uuid,
        reply: Result<Value, NodeUpdateError>,
    ) {
        let mut inner = self.inner.lock().expect("hub state");
        let Some(pending) = inner.node_updates.get(&request_id) else {
            return;
        };
        if pending.socket.client_id != client_id {
            return;
        }
        let reply = if self.paired_socket_current(&inner, &pending.socket) {
            reply
        } else {
            Err(NodeUpdateError::Disconnected)
        };
        if let Some(pending) = inner.node_updates.remove(&request_id) {
            let _ = pending.reply.send(reply);
        }
    }

    async fn check_node_update_socket(&self, client_id: &str, request_id: uuid::Uuid) -> bool {
        let socket = {
            let inner = self.inner.lock().expect("hub state");
            match inner.node_updates.get(&request_id) {
                Some(pending) if pending.socket.client_id == client_id => pending.socket.clone(),
                _ => return false,
            }
        };
        let authority = self
            .node_update_target(&socket.user_id, &socket.node_id)
            .await;
        let error = match authority {
            Ok(target)
                if target.client_id == client_id
                    && self.current_node(client_id).await == Some(true) =>
            {
                None
            }
            Err(NodeUpdateError::Permission) => Some(NodeUpdateError::Permission),
            _ => Some(NodeUpdateError::Disconnected),
        };
        if let Some(error) = error {
            self.finish_node_update(client_id, request_id, Err(error));
            return false;
        }
        let inner = self.inner.lock().expect("hub state");
        inner.node_updates.contains_key(&request_id) && self.paired_socket_current(&inner, &socket)
    }

    async fn receive_node_update(&self, client_id: &str, payload: &Value) {
        let Some(request_id) = payload
            .get("requestId")
            .and_then(Value::as_str)
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
        else {
            return;
        };
        if !self.check_node_update_socket(client_id, request_id).await {
            return;
        }
        let result = match payload
            .get("error")
            .and_then(Value::as_str)
            .filter(|error| !error.is_empty())
        {
            Some(error) => Err(NodeUpdateError::Remote(error.to_owned())),
            None => Ok(payload.get("result").cloned().unwrap_or_default()),
        };
        self.finish_node_update(client_id, request_id, result);
    }

    /// Queue a session event only for currently authorized bound clients.
    pub fn broadcast_to_session(&self, session_id: &str, kind: &str, payload: Value) -> usize {
        self.broadcast_to_session_excluding(session_id, kind, payload, None)
    }

    fn broadcast_to_session_excluding(
        &self,
        session_id: &str,
        kind: &str,
        payload: Value,
        excluded: Option<&str>,
    ) -> usize {
        self.fan_out_scoped(envelope(kind, Some(session_id), payload), |client| {
            let user_id = client.user_id.as_ref()?;
            if client.session_id.as_deref() != Some(session_id)
                || excluded == Some(client.id.as_str())
            {
                return None;
            }
            Some(DeliveryScope::Session {
                user_id: user_id.clone(),
                session_id: session_id.into(),
                generation: client.generation,
            })
        })
    }

    /// Queue local watch metadata only for the owner and session that registered it.
    pub(crate) fn broadcast_filesystem_changes(
        &self,
        user_id: &str,
        session_id: &str,
        payload: Value,
    ) -> usize {
        self.fan_out_scoped(
            envelope("fs.changes", Some(session_id), payload),
            |client| {
                (client.user_id.as_deref() == Some(user_id)
                    && client.session_id.as_deref() == Some(session_id)
                    && client.node.is_none())
                .then(|| DeliveryScope::FilesystemWatch {
                    user_id: user_id.to_owned(),
                    session_id: session_id.to_owned(),
                    generation: client.generation,
                })
            },
        )
    }

    /// Send a session event to every authenticated owner of the session, wherever their
    /// client is subscribed. Delivery rechecks authority.
    pub(crate) fn broadcast_to_session_owners(
        &self,
        session_id: &str,
        kind: &str,
        payload: Value,
    ) -> usize {
        if self.config.authorizer.is_none() && self.config.session_authority.is_none() {
            return 0;
        }
        self.fan_out_scoped(envelope(kind, Some(session_id), payload), |client| {
            Some(DeliveryScope::OwnerSessions {
                user_id: client.user_id.clone()?,
                session_ids: vec![session_id.to_owned()],
                generation: client.generation,
            })
        })
    }

    /// Virtual sessions are admitted only for consent delivery. The scope checks
    /// the workflow owner again when the frame leaves the outbound queue.
    pub(crate) async fn broadcast_consent_to_owners(
        &self,
        session_id: &str,
        kind: &str,
        mut payload: Value,
    ) -> usize {
        if !is_virtual_consent_session(session_id) {
            return self.broadcast_to_session_owners(session_id, kind, payload);
        }
        let Some(authority) = &self.config.session_authority else {
            return 0;
        };
        let Some(owner) = authority.virtual_consent_owner(session_id).await else {
            return 0;
        };
        if kind == "consent.required"
            && let Some(origin) = owner.origin_session_id
        {
            payload["originSessionId"] = json!(origin);
        }
        self.fan_out_scoped(envelope(kind, Some(session_id), payload), |client| {
            (client.user_id.as_deref() == Some(&owner.user_id) && client.node.is_none()).then(
                || DeliveryScope::ConsentSessions {
                    user_id: owner.user_id.clone(),
                    session_ids: vec![session_id.to_owned()],
                    generation: client.generation,
                },
            )
        })
    }

    /// A surface lifecycle event (`surface.updated` / `surface.disconnected`) for the same
    /// audience as the `surface.registry` snapshot: the surface's recorded owner, or, for an
    /// unowned surface, the owners of its session (rechecked at delivery). `index.ts` uses
    /// `broadcastAll`, which also reaches other users for a surface without a session; such a
    /// surface reaches nobody here.
    pub(crate) fn broadcast_surface_event(
        &self,
        owner: Option<&str>,
        session_id: Option<&str>,
        kind: &str,
        payload: Value,
    ) -> usize {
        match (owner, session_id) {
            (Some(owner), session_id) => self.fan_out_scoped(
                envelope(kind, Some(session_id.unwrap_or_default()), payload),
                |client| {
                    (client.node.is_none() && client.user_id.as_deref() == Some(owner)).then_some(
                        DeliveryScope::Unscoped {
                            generation: client.generation,
                            requires_auth: true,
                        },
                    )
                },
            ),
            (None, Some(session_id)) => self.broadcast_to_session_owners(session_id, kind, payload),
            (None, None) => 0,
        }
    }

    /// Client apps with an open socket for `user_id`, or for anyone when `None`
    /// (`ws.ts` `liveSurfaces`).
    pub(crate) fn live_surfaces(&self, user_id: Option<&str>) -> Vec<String> {
        let inner = self.inner.lock().expect("hub state");
        let mut surfaces: Vec<String> = inner
            .clients
            .values()
            .filter(|client| user_id.is_none_or(|user| client.user_id.as_deref() == Some(user)))
            .map(|client| client.surface.to_owned())
            .collect();
        surfaces.sort();
        surfaces.dedup();
        surfaces
    }

    /// An attention event built for each receiving client's app (`ws.ts` `broadcastBySurface`).
    /// It reaches the owners of `session_id` (rechecked at delivery), only `user_id`'s sockets
    /// when the item names a user; an item with no session reaches only its named user. Where
    /// `index.ts` falls back to every socket for an item with no user and no session, nobody
    /// receives it here.
    pub(crate) fn broadcast_attention(
        &self,
        user_id: Option<&str>,
        session_id: &str,
        build: &dyn Fn(&str) -> Value,
    ) -> usize {
        if session_id.is_empty() {
            let Some(user_id) = user_id else {
                return 0;
            };
            return self.fan_out_each(|client| {
                (client.node.is_none() && client.user_id.as_deref() == Some(user_id)).then(|| {
                    (
                        DeliveryScope::Unscoped {
                            generation: client.generation,
                            requires_auth: true,
                        },
                        build(client.surface),
                    )
                })
            });
        }
        if is_virtual_consent_session(session_id) {
            let Some(user_id) = user_id else {
                return 0;
            };
            return self.fan_out_each(|client| {
                if client.node.is_some() || client.user_id.as_deref() != Some(user_id) {
                    return None;
                }
                let event = build(client.surface);
                (event["payload"]["kind"] == "consent").then(|| {
                    (
                        DeliveryScope::ConsentSessions {
                            user_id: user_id.to_owned(),
                            session_ids: vec![session_id.to_owned()],
                            generation: client.generation,
                        },
                        event,
                    )
                })
            });
        }
        if self.config.authorizer.is_none() && self.config.session_authority.is_none() {
            return 0;
        }
        self.fan_out_each(|client| {
            let owner = client.user_id.clone()?;
            if client.node.is_some() || user_id.is_some_and(|user| user != owner) {
                return None;
            }
            Some((
                DeliveryScope::OwnerSessions {
                    user_id: owner,
                    session_ids: vec![session_id.to_owned()],
                    generation: client.generation,
                },
                build(client.surface),
            ))
        })
    }

    /// Force clients to reconnect and reconcile state after an event stream gap.
    pub(crate) fn disconnect_for_reconciliation(&self) {
        self.inner.lock().expect("hub state").clients.clear();
    }

    /// Mirror of `broadcastToUser`: every authorized client of one user,
    /// regardless of which session that client subscribed to.
    ///
    pub fn broadcast_to_user(&self, user_id: &str, kind: &str, payload: Value) -> usize {
        self.broadcast_user_event(user_id, envelope(kind, None, payload))
    }

    pub(crate) fn publish_notification_cleared(&self, user: &str, session: &str, state: Value) {
        if session.is_empty() {
            self.broadcast_user_event(
                user,
                envelope("notification.cleared", Some(""), state.clone()),
            );
        } else {
            self.broadcast_to_user_session(user, session, "notification.cleared", state.clone());
        }
        if let Some(read) = &self.config.chat_notification_read {
            read(user.to_owned(), state);
        }
    }

    pub(crate) async fn clear_chat_notification(
        self: &Arc<Self>,
        user: &str,
        session: &str,
        id: &str,
    ) -> bool {
        use crate::ws_user_authority::ChatNotificationRead;
        let Some(authority) = &self.config.session_authority else {
            return false;
        };
        let hub = self.clone();
        match authority
            .read_chat_notification(user, session, id, move |owner, session, state| {
                hub.publish_notification_cleared(&owner, &session, state);
            })
            .await
        {
            ChatNotificationRead::Forbidden => false,
            ChatNotificationRead::Unchanged => true,
            ChatNotificationRead::Cleared(delivery) => {
                let _ = delivery.await;
                true
            }
        }
    }

    pub(crate) fn broadcast_user_event(&self, user_id: &str, event: Value) -> usize {
        self.fan_out_scoped(event, |client| {
            client
                .user_id
                .as_deref()
                .is_some_and(|bound| bound == user_id)
                .then_some(DeliveryScope::Unscoped {
                    generation: client.generation,
                    requires_auth: true,
                })
        })
    }

    pub(crate) fn broadcast_project_activity(
        &self,
        project_id: &str,
        timestamp: &str,
        audience: &[String],
    ) -> usize {
        if self.config.session_authority.is_none() {
            return 0;
        }
        let event = serde_json::json!({
            "type": "project.activity",
            "sessionId": "",
            "timestamp": timestamp,
            "payload": {"projectId": project_id, "lastActiveAt": timestamp},
        });
        let audience: HashSet<&str> = audience.iter().map(String::as_str).collect();
        self.fan_out_scoped(event, |client| {
            let user_id = client.user_id.as_ref()?;
            (client.node.is_none() && audience.contains(user_id.as_str())).then(|| {
                DeliveryScope::ProjectActivity {
                    user_id: user_id.clone(),
                    project_id: project_id.to_owned(),
                    generation: client.generation,
                }
            })
        })
    }

    /// Send a session-labelled event to the owning user, including clients not bound to that session.
    pub fn broadcast_to_user_session(
        &self,
        user_id: &str,
        session_id: &str,
        kind: &str,
        payload: Value,
    ) -> usize {
        self.fan_out_scoped(envelope(kind, Some(session_id), payload), |client| {
            (client.user_id.as_deref() == Some(user_id)).then(|| DeliveryScope::OwnerSessions {
                user_id: user_id.to_owned(),
                session_ids: vec![session_id.to_owned()],
                generation: client.generation,
            })
        })
    }

    /// Mirror of `broadcastAll`: every authorized client on the hub.
    ///
    /// `broadcastAll` additionally applies `canAccessSession` when the event
    /// names a session; this envelope carries no session, so that filter is
    /// trivially satisfied. Paired-node sockets do not receive user broadcasts.
    pub fn broadcast_all(&self, kind: &str, payload: Value) -> usize {
        self.broadcast_gateway_event(envelope(kind, None, payload))
    }

    pub(crate) fn broadcast_channel_status_changed(&self, id: &str) {
        self.broadcast_gateway_event(envelope(
            "channel.status.changed",
            Some(""),
            json!({"id": id}),
        ));
    }

    pub(crate) fn broadcast_messenger_bridge_status_changed(&self) {
        self.broadcast_gateway_event(envelope(
            "messenger.bridge-status.changed",
            Some(""),
            json!({}),
        ));
    }

    fn broadcast_gateway_event(&self, event: Value) -> usize {
        self.fan_out_scoped(event, |client| {
            client.node.is_none().then_some(DeliveryScope::Unscoped {
                generation: client.generation,
                requires_auth: true,
            })
        })
    }

    /// `ws.ts` `canAccessShare` as a delivery scope: an authenticated user client, and for a
    /// chat-owned share an owner of that chat (rechecked at delivery).
    fn share_scope(client: &ClientEntry, share: &Value) -> Option<DeliveryScope> {
        if client.node.is_some() {
            return None;
        }
        let user_id = client.user_id.clone()?;
        Some(
            match share
                .get("chatId")
                .and_then(Value::as_str)
                .filter(|chat| !chat.is_empty())
            {
                Some(chat) => DeliveryScope::OwnerSessions {
                    user_id,
                    session_ids: vec![chat.to_owned()],
                    generation: client.generation,
                },
                None => DeliveryScope::Unscoped {
                    generation: client.generation,
                    requires_auth: true,
                },
            },
        )
    }

    /// `ws.ts` `broadcastScreenShareState`: the share's state to clients that may access it.
    pub fn broadcast_screen_share_state(&self, share: &Value) -> usize {
        self.fan_out_scoped(
            envelope("screen-share:state-update", Some(""), share.clone()),
            |client| Self::share_scope(client, share),
        )
    }

    /// `ws.ts` `broadcastScreenShareControlHandoff`: who is driving the shared screen.
    pub fn broadcast_screen_share_control_handoff(
        &self,
        share: &Value,
        session_id: &str,
        control_owner: &str,
    ) -> usize {
        self.fan_out_scoped(
            envelope(
                "screen-share:control-handoff",
                Some(""),
                json!({"sessionId": session_id, "controlOwner": control_owner}),
            ),
            |client| Self::share_scope(client, share),
        )
    }

    /// `ws.ts` `sendScreenShareStartRequest`: tell the host and viewer devices to begin. A
    /// chat-owned request reaches only owners of that chat.
    pub fn send_screen_share_start_request(
        &self,
        session_id: &str,
        host_device_id: &str,
        viewer_device_ids: Option<&[String]>,
        extras: &Value,
    ) -> usize {
        let mut targets: HashSet<&str> = HashSet::from([host_device_id]);
        targets.extend(
            viewer_device_ids
                .unwrap_or_default()
                .iter()
                .map(String::as_str),
        );
        let mut payload = json!({"sessionId": session_id, "hostDeviceId": host_device_id});
        if let Some(viewers) = viewer_device_ids {
            payload["viewerDeviceIds"] = json!(viewers);
        }
        if let Some(extras) = extras.as_object() {
            for (key, value) in extras {
                payload[key] = value.clone();
            }
        }
        let scope_share = json!({"chatId": extras.get("chatId").cloned().unwrap_or_default()});
        self.fan_out_scoped(
            envelope("screen-share:start-request", Some(""), payload),
            |client| {
                let device = client.device_id.as_deref()?;
                targets
                    .contains(device)
                    .then(|| Self::share_scope(client, &scope_share))
                    .flatten()
            },
        )
    }

    /// Deliver one screen-share message to the clients of `device_id` that may access `share`.
    fn send_to_share_device(
        &self,
        device_id: &str,
        excluded_device: Option<&str>,
        share: &Value,
        kind: &str,
        payload: Value,
    ) -> usize {
        self.fan_out_scoped(envelope(kind, Some(""), payload), |client| {
            let device = client.device_id.as_deref()?;
            if device != device_id || excluded_device == Some(device) {
                return None;
            }
            Self::share_scope(client, share)
        })
    }

    /// Resource key must be supplied by trusted server code, not inferred from payload.
    pub fn broadcast_to_resource(&self, key: &str, kind: &str, payload: Value) -> usize {
        self.fan_out_scoped(envelope(kind, None, payload), |client| {
            let user_id = client.user_id.as_ref()?;
            if !client.subscriptions.contains(key) {
                return None;
            }
            Some(DeliveryScope::Resource {
                user_id: user_id.clone(),
                key: key.into(),
                generation: client.generation,
            })
        })
    }

    /// Connected client IDs currently subscribed to `terminal_id`.
    pub fn terminal_subscriber_ids(&self, terminal_id: &str) -> Vec<String> {
        let inner = self.inner.lock().expect("hub state");
        inner
            .clients
            .iter()
            .filter(|(_, client)| client.user_id.is_some() && client.terminals.contains(terminal_id))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Terminal ID must come from the trusted terminal registry, never from event payloads.
    pub fn broadcast_to_terminal(&self, terminal_id: &str, kind: &str, payload: Value) -> usize {
        self.fan_out_scoped(envelope(kind, None, payload), |client| {
            let user_id = client.user_id.as_ref()?;
            client
                .terminals
                .contains(terminal_id)
                .then(|| DeliveryScope::Terminal {
                    user_id: user_id.clone(),
                    terminal_id: terminal_id.into(),
                    generation: client.generation,
                })
        })
    }

    /// Sends one terminal frame to a single client under the same terminal delivery scope as
    /// [`Self::broadcast_to_terminal`]: the client must be subscribed and authorized now.
    pub fn send_to_terminal_subscriber(
        &self,
        client_id: &str,
        terminal_id: &str,
        kind: &str,
        payload: Value,
    ) -> bool {
        let scope = {
            let inner = self.inner.lock().expect("hub state");
            let Some(client) = inner.clients.get(client_id) else {
                return false;
            };
            let Some(user_id) = client.user_id.clone() else {
                return false;
            };
            if !client.terminals.contains(terminal_id) {
                return false;
            }
            DeliveryScope::Terminal {
                user_id,
                terminal_id: terminal_id.into(),
                generation: client.generation,
            }
        };
        if !self.authorized(&scope) {
            return false;
        }
        let mut inner = self.inner.lock().expect("hub state");
        if !inner
            .clients
            .get(client_id)
            .is_some_and(|client| Self::matches_scope(client, &scope))
        {
            return false;
        }
        Self::enqueue_client(&mut inner, client_id, envelope(kind, None, payload), scope)
    }

    fn matches_scope(client: &ClientEntry, scope: &DeliveryScope) -> bool {
        match scope {
            DeliveryScope::NodeUpdate { generation, .. }
            | DeliveryScope::FilesystemRead { generation, .. }
            | DeliveryScope::RemoteOp { generation, .. } => {
                Self::credential_current(client)
                    && client.generation == *generation
                    && client.node.is_some()
            }
            DeliveryScope::Unscoped {
                generation,
                requires_auth,
            } => {
                client.generation == *generation
                    && (!requires_auth || Self::credential_current(client))
            }
            DeliveryScope::OwnerSessions {
                user_id,
                generation,
                ..
            } => {
                // Account-wide events survive chat and resource rebinding.
                // They still expire when the socket changes authentication.
                Self::credential_current(client)
                    && client.node.is_none()
                    && (client.identity_generation..=client.generation).contains(generation)
                    && client.user_id.as_ref() == Some(user_id)
            }
            DeliveryScope::ConsentSessions {
                user_id,
                generation,
                ..
            }
            | DeliveryScope::ProjectActivity {
                user_id,
                generation,
                ..
            } => {
                Self::credential_current(client)
                    && client.generation == *generation
                    && client.user_id.as_ref() == Some(user_id)
                    && client.node.is_none()
            }
            DeliveryScope::Session {
                user_id,
                session_id,
                generation,
            }
            | DeliveryScope::FilesystemWatch {
                user_id,
                session_id,
                generation,
            } => {
                Self::credential_current(client)
                    && client.generation == *generation
                    && client.user_id.as_ref() == Some(user_id)
                    && client.session_id.as_ref() == Some(session_id)
            }
            DeliveryScope::Resource {
                user_id,
                key,
                generation,
            } => {
                Self::credential_current(client)
                    && client.generation == *generation
                    && client.user_id.as_ref() == Some(user_id)
                    && client.subscriptions.contains(key)
            }
            DeliveryScope::Terminal {
                user_id,
                terminal_id,
                generation,
            } => {
                Self::credential_current(client)
                    && client.generation == *generation
                    && client.user_id.as_ref() == Some(user_id)
                    && client.terminals.contains(terminal_id)
            }
        }
    }

    // Authority implementations must be local, bounded, non-blocking and non-panicking.
    // Calls are outside the hub mutex, but synchronous calls cannot be preempted here.
    //
    // An absent authorizer is *not* a denial: ws.ts consults `canAccess*` only when the
    // callback is configured (`client.accessCheck?.() !== false`), so a hub built without
    // one still delivers to every client whose scope matches. Treating "no authorizer" as
    // "deny" made every scoped fan-out deliver to zero clients.
    fn authorized(&self, scope: &DeliveryScope) -> bool {
        if matches!(scope, DeliveryScope::FilesystemWatch { .. })
            && self.config.session_authority.is_none()
        {
            return false;
        }
        if let DeliveryScope::ConsentSessions {
            user_id,
            session_ids,
            ..
        } = scope
        {
            return session_ids.iter().all(|session| {
                if is_virtual_consent_session(session) {
                    return self.config.session_authority.is_some();
                }
                self.config.authorizer.as_ref().map_or_else(
                    || self.config.session_authority.is_some(),
                    |authorizer| {
                        authorizer
                            .can_access_session(user_id, session)
                            .unwrap_or(false)
                    },
                )
            });
        }
        let Some(authorizer) = self.config.authorizer.as_ref() else {
            // Session binding retains the reference's optional callback behavior;
            // resource and terminal access require an explicit authority.
            return matches!(
                scope,
                DeliveryScope::Unscoped { .. }
                    | DeliveryScope::Session { .. }
                    | DeliveryScope::OwnerSessions { .. }
                    | DeliveryScope::FilesystemWatch { .. }
            ) || matches!(scope, DeliveryScope::ProjectActivity { .. })
                && self.config.session_authority.is_some();
        };
        match scope {
            DeliveryScope::NodeUpdate { .. }
            | DeliveryScope::FilesystemRead { .. }
            | DeliveryScope::RemoteOp { .. }
            | DeliveryScope::Unscoped { .. } => true,
            DeliveryScope::ProjectActivity { .. } => self.config.session_authority.is_some(),
            DeliveryScope::ConsentSessions { .. } => unreachable!("consent scope handled above"),
            DeliveryScope::OwnerSessions {
                user_id,
                session_ids,
                ..
            } => session_ids.iter().all(|session| {
                authorizer
                    .can_access_session(user_id, session)
                    .unwrap_or(false)
            }),
            DeliveryScope::Session {
                user_id,
                session_id,
                ..
            }
            | DeliveryScope::FilesystemWatch {
                user_id,
                session_id,
                ..
            } => authorizer
                .can_access_session(user_id, session_id)
                .unwrap_or(false),
            DeliveryScope::Resource { user_id, key, .. } => authorizer
                .can_access_resource(user_id, key)
                .unwrap_or(false),
            DeliveryScope::Terminal {
                user_id,
                terminal_id,
                ..
            } => authorizer
                .can_access_terminal(user_id, terminal_id)
                .unwrap_or(false),
        }
    }

    fn fan_out_scoped(
        &self,
        value: Value,
        scope_for: impl Fn(&ClientEntry) -> Option<DeliveryScope>,
    ) -> usize {
        self.fan_out_each(|client| scope_for(client).map(|scope| (scope, value.clone())))
    }

    /// `fan_out_scoped` with a message built for each receiving client.
    fn fan_out_each(
        &self,
        message_for: impl Fn(&ClientEntry) -> Option<(DeliveryScope, Value)>,
    ) -> usize {
        let candidates: Vec<_> = {
            let inner = self.inner.lock().expect("hub state");
            inner
                .clients
                .iter()
                .filter_map(|(id, c)| {
                    message_for(c)
                        .map(|(scope, value)| (id.clone(), c.outbound.clone(), scope, value))
                })
                .collect()
        };
        let mut delivered = 0;
        for (id, sender, scope, value) in candidates {
            if !self.authorized(&scope) {
                continue;
            }
            let mut inner = self.inner.lock().expect("hub state");
            let Some(client) = inner.clients.get_mut(&id) else {
                continue;
            };
            if !client.outbound.same_channel(&sender) || !Self::matches_scope(client, &scope) {
                continue;
            }
            match client.outbound.try_send(OutboundMessage { value, scope }) {
                Ok(()) => delivered += 1,
                Err(_) => {
                    client.dropped = client.dropped.saturating_add(1);
                    inner.clients.remove(&id);
                }
            }
        }
        delivered
    }

    fn may_deliver(&self, client_id: &str, scope: &DeliveryScope) -> bool {
        let sender = {
            let inner = self.inner.lock().expect("hub state");
            let Some(client) = inner.clients.get(client_id) else {
                return false;
            };
            if !Self::matches_scope(client, scope) {
                return false;
            }
            client.outbound.clone()
        };
        if !self.authorized(scope) {
            return false;
        }
        let inner = self.inner.lock().expect("hub state");
        inner
            .clients
            .get(client_id)
            .is_some_and(|c| c.outbound.same_channel(&sender) && Self::matches_scope(c, scope))
    }

    async fn may_deliver_with_session_authority(
        &self,
        client_id: &str,
        scope: &DeliveryScope,
    ) -> bool {
        match scope {
            DeliveryScope::NodeUpdate { request_id, .. } => {
                return self.check_node_update_socket(client_id, *request_id).await;
            }
            DeliveryScope::FilesystemRead { request_id, .. } => {
                return self
                    .check_filesystem_socket(client_id, *request_id)
                    .await
                    .is_some();
            }
            DeliveryScope::RemoteOp { request_id, .. } => {
                return self.may_deliver_remote_op(client_id, *request_id).await;
            }
            _ => {}
        }
        if !self.may_deliver(client_id, scope) {
            return false;
        }
        if let Some(authority) = &self.config.session_authority {
            match scope {
                DeliveryScope::ProjectActivity {
                    user_id,
                    project_id,
                    ..
                } if !authority
                    .can_receive_project_activity(user_id, project_id)
                    .await =>
                {
                    return false;
                }
                DeliveryScope::OwnerSessions {
                    user_id,
                    session_ids,
                    ..
                } => {
                    for session_id in session_ids {
                        if !authority.session_owned(user_id, session_id).await {
                            return false;
                        }
                    }
                }
                DeliveryScope::ConsentSessions {
                    user_id,
                    session_ids,
                    ..
                } => {
                    for session_id in session_ids {
                        let permitted = if is_virtual_consent_session(session_id) {
                            authority
                                .virtual_consent_owner(session_id)
                                .await
                                .is_some_and(|owner| owner.user_id == *user_id)
                        } else {
                            authority.session_owned(user_id, session_id).await
                        };
                        if !permitted {
                            return false;
                        }
                    }
                }
                DeliveryScope::Session {
                    user_id,
                    session_id,
                    ..
                } if !authority.session_owned(user_id, session_id).await => return false,
                DeliveryScope::FilesystemWatch {
                    user_id,
                    session_id,
                    ..
                } => {
                    if !authority.session_owned(user_id, session_id).await
                        || !authority.can_read_filesystem_watch(user_id).await
                    {
                        return false;
                    }
                }
                _ => {}
            }
        }
        self.may_deliver(client_id, scope)
    }

    /// `allow_when_unconfigured` mirrors ws.ts: binding a *session* from the `subscribe`
    /// control message refuses only when an access callback exists and denies
    /// (`canAccessSession && !canAccessSession(...)`, L501-513). Resource and terminal
    /// subscriptions, like delivery, keep the deny-by-default rule.
    fn bind_checked(
        &self,
        client_id: &str,
        id: &str,
        kind: u8,
        allow_when_unconfigured: bool,
    ) -> bool {
        if id.is_empty() {
            return false;
        }
        let (user_id, generation, sender) = {
            let inner = self.inner.lock().expect("hub state");
            let Some(c) = inner.clients.get(client_id) else {
                return false;
            };
            let Some(user) = c.user_id.as_ref().filter(|_| Self::credential_current(c)) else {
                return false;
            };
            (user.clone(), c.generation, c.outbound.clone())
        };
        let scope = match kind {
            0 => DeliveryScope::Session {
                user_id,
                session_id: id.into(),
                generation,
            },
            1 => DeliveryScope::Resource {
                user_id,
                key: id.into(),
                generation,
            },
            _ => DeliveryScope::Terminal {
                user_id,
                terminal_id: id.into(),
                generation,
            },
        };
        let permitted = match (&scope, allow_when_unconfigured) {
            (DeliveryScope::Session { .. }, true) if self.config.authorizer.is_none() => true,
            _ => self.authorized(&scope),
        };
        if !permitted {
            return false;
        }
        let mut inner = self.inner.lock().expect("hub state");
        let Some(c) = inner.clients.get_mut(client_id) else {
            return false;
        };
        if !Self::credential_current(c)
            || c.generation != generation
            || !c.outbound.same_channel(&sender)
        {
            return false;
        }
        c.generation = c.generation.wrapping_add(1);
        match kind {
            0 => c.session_id = Some(id.into()),
            1 => {
                c.subscriptions.insert(id.into());
            }
            _ => {
                c.terminals.insert(id.into());
            }
        }
        true
    }

    pub fn bind_session(&self, client_id: &str, session_id: &str) -> bool {
        self.bind_checked(client_id, session_id, 0, true)
    }

    /// Apply both halves of a shared socket subscription after checking chat access.
    async fn bind_browser_subscription(
        &self,
        client_id: &str,
        session_id: Option<&str>,
        device_id: Option<&str>,
    ) -> bool {
        let (user_id, generation, sender) = {
            let inner = self.inner.lock().expect("hub state");
            let Some(client) = inner.clients.get(client_id) else {
                return false;
            };
            let Some(user) = client
                .user_id
                .as_ref()
                .filter(|_| Self::credential_current(client))
            else {
                return false;
            };
            (user.clone(), client.generation, client.outbound.clone())
        };
        if let Some(session_id) = session_id {
            let scope = DeliveryScope::Session {
                user_id: user_id.clone(),
                session_id: session_id.into(),
                generation,
            };
            if !self.authorized(&scope)
                || match &self.config.session_authority {
                    Some(authority) => !authority.session_owned(&user_id, session_id).await,
                    None => false,
                }
            {
                return false;
            }
        }
        let mut inner = self.inner.lock().expect("hub state");
        let Some(client) = inner.clients.get_mut(client_id) else {
            return false;
        };
        if !Self::credential_current(client)
            || client.generation != generation
            || client.user_id.as_deref() != Some(&user_id)
            || !client.outbound.same_channel(&sender)
        {
            return false;
        }
        client.generation = client.generation.wrapping_add(1);
        client.session_id = session_id.map(str::to_owned);
        client.device_id = device_id.map(str::to_owned);
        true
    }
    pub fn subscribe(&self, client_id: &str, key: &str) -> bool {
        self.bind_checked(client_id, key, 1, false)
    }
    pub fn subscribe_terminal(&self, client_id: &str, id: &str) -> bool {
        self.bind_checked(client_id, id, 2, false)
    }
    pub(crate) fn subscribe_terminal_with_ack(
        &self,
        client_id: &str,
        id: &str,
        acknowledgement: Value,
    ) -> bool {
        // Binding advances the delivery generation. Queue the neutral receipt afterwards,
        // under the replay lock when present, before the first replay or live chunk.
        // A denied terminal is indistinguishable from an absent terminal.
        let admitted = self.subscribe_terminal(client_id, id);
        self.send_to_client(client_id, acknowledgement) && admitted
    }
    pub fn unsubscribe_terminal(&self, client_id: &str, id: &str) -> bool {
        let mut inner = self.inner.lock().expect("hub state");
        let Some(c) = inner.clients.get_mut(client_id) else {
            return false;
        };
        let removed = c.terminals.remove(id);
        if removed {
            c.generation = c.generation.wrapping_add(1);
        }
        removed
    }

    pub fn unsubscribe(&self, client_id: &str, key: &str) -> bool {
        match self
            .inner
            .lock()
            .expect("hub state")
            .clients
            .get_mut(client_id)
        {
            Some(client) => {
                let removed = client.subscriptions.remove(key);
                if removed {
                    client.generation = client.generation.wrapping_add(1);
                }
                removed
            }
            None => false,
        }
    }

    /// Authenticate the identity without granting access to its claimed session.
    ///
    /// Integration requires an authorizer accepting `(user_id, session_id)` and
    /// `(user_id, resource_kind, resource_id)`, returning an explicit allow/deny
    /// (errors deny). Session binding and each resource delivery must consult it,
    /// including revocation; the caller must supply trusted resource identities.
    /// Reauthentication clears previous bindings and subscriptions.
    pub fn authenticate_client(&self, client_id: &str, identity: WsIdentity) -> Option<String> {
        let mut inner = self.inner.lock().expect("hub state");
        let client = inner.clients.get_mut(client_id)?;
        client.reset_login();
        client.authenticated = Self::identity_current(&identity);
        client.expires_at = identity.expires_at;
        client.user_id = Some(identity.user_id);
        None
    }

    /// Android's bundled WebView uses a different origin from the gateway.
    /// Require an explicit, current account token before switching protocols.
    /// The normal socket admission still rechecks the account after upgrade.
    pub(crate) async fn admits_mobile_origin(&self, request: &HandshakeRequest) -> bool {
        if request.path() != "/"
            || request.header("origin") != Some("https://localhost")
            || request.client_surface() != "mobile"
        {
            return false;
        }
        let Some(authority) = &self.config.user_authority else {
            return false;
        };
        let Some(token) = request.query_value("token").filter(|v| !v.is_empty()) else {
            return false;
        };
        let Ok(identity) = self.config.token_verifier.verify(&token) else {
            return false;
        };
        Self::identity_current(&identity)
            && authority.user_exists(&identity.user_id).await
            && Self::identity_current(&identity)
    }

    /// Clear the old login before waiting. A denied user must not retry as a node.
    async fn login(&self, client_id: &str, token: &str) -> Login {
        let (version, previous_session) = {
            let mut inner = self.inner.lock().expect("hub state");
            if inner
                .clients
                .get(client_id)
                .is_some_and(|c| c.node.is_some())
            {
                self.disconnect_registered_nodes(&mut inner, client_id);
            }
            let Some(client) = inner.clients.get_mut(client_id) else {
                return Login::Superseded;
            };
            let bound = client.session_id.take();
            client.reset_login();
            (client.version(), bound)
        };

        if let Some(identity) = self
            .config
            .token_verifier
            .verify(token)
            .ok()
            .filter(Self::identity_current)
        {
            let known = match &self.config.user_authority {
                Some(authority) => authority.user_exists(&identity.user_id).await,
                None => true,
            };
            let mut inner = self.inner.lock().expect("hub state");
            let Some(client) = inner
                .clients
                .get_mut(client_id)
                .filter(|c| version.matches(c))
            else {
                return Login::Superseded;
            };
            if !known || !Self::identity_current(&identity) {
                return Login::Denied(previous_session);
            }
            client.authenticated = true;
            client.expires_at = identity.expires_at;
            client.user_id = Some(identity.user_id.clone());
            return Login::Admitted(identity.user_id);
        }

        let node = match &self.config.session_authority {
            Some(authority) if !token.is_empty() => authority.resolve_node(token).await,
            _ => None,
        };
        let user_id = {
            let mut inner = self.inner.lock().expect("hub state");
            let Some(client) = inner
                .clients
                .get_mut(client_id)
                .filter(|c| version.matches(c))
            else {
                return Login::Superseded;
            };
            let Some(node) = node else {
                return Login::Denied(previous_session);
            };
            let user = node.user_id.clone();
            client.node = Some((token.to_owned(), node));
            client.authenticated = true;
            client.expires_at = u64::MAX;
            user
        };
        // A revocation can commit between resolution and publication.
        let current = self.current_node(client_id).await == Some(true);
        let mut inner = self.inner.lock().expect("hub state");
        let Some(client) = inner
            .clients
            .get_mut(client_id)
            .filter(|c| version.matches(c))
        else {
            return Login::Superseded;
        };
        if !current {
            client.reset_login();
            return Login::Denied(previous_session);
        }
        Login::Admitted(user_id)
    }

    async fn current_node(&self, client_id: &str) -> Option<bool> {
        let (token, identity, generation, sender) = {
            let inner = self.inner.lock().expect("hub state");
            let client = inner.clients.get(client_id)?;
            let (token, identity) = client.node.clone()?;
            (token, identity, client.generation, client.outbound.clone())
        };
        let resolved = match &self.config.session_authority {
            Some(authority) => authority.resolve_node(&token).await,
            None => None,
        };
        let inner = self.inner.lock().expect("hub state");
        Some(inner.clients.get(client_id).is_some_and(|client| {
            client.authenticated
                && client.generation == generation
                && client.outbound.same_channel(&sender)
                && client.node.as_ref() == Some(&(token, identity.clone()))
                && resolved.as_ref() == Some(&identity)
        }))
    }

    /// Recheck the live identity before protected work.
    ///
    /// A revoked user, a failed lookup, a replaced connection or an expired
    /// credential all deny. Delivery that was already queued is blocked by the
    /// cleared credential, not by cancelling the queue.
    async fn revalidate_identity(&self, client_id: &str) -> bool {
        if let Some(current) = self.current_node(client_id).await {
            return current;
        }
        match self.config.user_authority.clone() {
            Some(authority) => self.current_user(client_id, authority.as_ref()).await,
            None => self.has_authority(client_id),
        }
    }

    fn session_binding(&self, client_id: &str) -> Option<String> {
        let inner = self.inner.lock().expect("hub state");
        inner
            .clients
            .get(client_id)
            .and_then(|client| client.session_id.clone())
    }

    /// Invalidate a denied credential and enqueue its public error together.
    /// A delayed denial must never reach a replacement socket or a new login.
    async fn authorize_control(&self, client_id: &str) -> bool {
        let (version, current) = {
            let inner = self.inner.lock().expect("hub state");
            let Some(client) = inner.clients.get(client_id) else {
                return false;
            };
            (client.version(), Self::credential_current(client))
        };
        let allowed = current && self.revalidate_identity(client_id).await;
        let mut inner = self.inner.lock().expect("hub state");
        let Some(client) = inner.clients.get(client_id).filter(|c| version.matches(c)) else {
            return false;
        };
        if allowed && Self::credential_current(client) {
            return true;
        }
        if client.node.is_some() {
            self.disconnect_registered_nodes(&mut inner, client_id);
        }
        if let Some(client) = inner.clients.get_mut(client_id) {
            if client.authenticated || client.user_id.is_some() || client.node.is_some() {
                client.reset_login();
            }
            let scope = DeliveryScope::Unscoped {
                generation: client.generation,
                requires_auth: false,
            };
            Self::enqueue_client(
                &mut inner,
                client_id,
                error_envelope(None, "UNAUTHORIZED", ACCESS_REQUIRED),
                scope,
            );
        }
        false
    }

    /// Shut the hub down: reject in-flight terminal ops and close every socket
    /// with `1001` (TS `stop()` -> `rejectPending` + `1001` close).
    pub fn stop(&self) {
        {
            let mut inner = self.inner.lock().expect("hub state");
            if inner.stopped {
                return;
            }
            inner.stopped = true;
            inner.node_updates.clear();
            inner.filesystem_reads.clear();
            inner.remote_ops.clear();
            inner.remote_background.clear();
            inner.architecture_renders.clear();
        }
        let _ = self.shutdown.send("gateway shutting down".into());
    }

    /// Re-subscribe a connection task to shutdown notifications.
    pub fn shutdown_receiver(&self) -> broadcast::Receiver<String> {
        self.shutdown.subscribe()
    }

    fn register(
        &self,
        id: &str,
        surface: &'static str,
        outbound: mpsc::Sender<OutboundMessage>,
    ) -> oneshot::Receiver<()> {
        let (disconnect, receiver) = oneshot::channel();
        let mut inner = self.inner.lock().expect("hub state");
        inner.clients.insert(
            id.to_string(),
            ClientEntry {
                node: None,
                terminal_grant: tokio::sync::watch::channel(()).0,
                device_epochs: Default::default(),
                id: id.to_string(),
                surface,
                user_id: None,
                session_id: None,
                device_id: None,
                authenticated: false,
                expires_at: 0,
                subscriptions: HashSet::new(),
                terminals: HashSet::new(),
                generation: 0,
                identity_generation: 0,
                outbound,
                disconnect: Some(disconnect),
                dropped: 0,
                connected_at: Instant::now(),
            },
        );
        receiver
    }

    /// Disconnect active sockets for credentials just revoked by the owner.
    pub(crate) fn revoke_node_connections(&self, node_id: &str) {
        let mut inner = self.inner.lock().expect("hub state");
        let mut revoked = Vec::new();
        for client in inner.clients.values_mut() {
            if let Some((_, node)) = &client.node
                && node.node_id == node_id
                && let Some(disconnect) = client.disconnect.take()
            {
                client.authenticated = false;
                client.generation = client.generation.wrapping_add(1);
                let _ = disconnect.send(());
                revoked.push(client.id.clone());
            }
        }
        for id in revoked {
            self.disconnect_registered_nodes(&mut inner, &id);
        }
    }

    fn node_connection_revoked(&self, id: &str) -> bool {
        self.inner
            .lock()
            .expect("hub state")
            .clients
            .get(id)
            .is_some_and(|client| client.disconnect.is_none())
    }

    fn unregister(&self, id: &str) {
        self.ui_control.unregister_client(id);
        if let Some(replay) = &self.config.terminal_replay {
            replay.disconnect_viewer(self, id);
        }
        if let Some(messenger) = &self.config.messenger {
            messenger.unregister(id);
        }
        let mut inner = self.inner.lock().expect("hub state");
        inner.clients.remove(id);
        self.disconnect_registered_nodes(&mut inner, id);
    }

    fn disconnect_registered_nodes(&self, inner: &mut HubInner, id: &str) {
        inner
            .node_updates
            .retain(|_, pending| pending.socket.client_id != id);
        inner
            .filesystem_reads
            .retain(|_, pending| pending.socket.client_id != id);
        inner
            .remote_ops
            .retain(|_, pending| pending.socket.client_id != id);
        inner
            .remote_background
            .retain(|_, pending| pending.socket.client_id != id);
        if let Some(nodes) = &self.config.nodes {
            for (node, filesystem_owner) in nodes.disconnect_client(id) {
                if let Some(control) = &self.config.screen_control {
                    control.node_disconnected(&node.id);
                }
                Self::enqueue_node_event(
                    inner,
                    envelope(
                        "node.disconnected",
                        Some(""),
                        json!({"nodeId": node.id, "node": node}),
                    ),
                    None,
                );
                if let Some(owner) = filesystem_owner {
                    Self::enqueue_node_event(
                        inner,
                        envelope("fs.node-disconnected", Some(""), json!({"nodeId": node.id})),
                        Some(&owner),
                    );
                }
            }
        }
    }

    /// Queue node lifecycle changes in registry order. Delivery still checks each user's generation.
    fn enqueue_node_event(inner: &mut HubInner, value: Value, owner: Option<&str>) {
        inner.clients.retain(|_, client| {
            if client.node.is_some()
                || !Self::credential_current(client)
                || owner.is_some_and(|id| client.user_id.as_deref() != Some(id))
            {
                return true;
            }
            client
                .outbound
                .try_send(OutboundMessage {
                    value: value.clone(),
                    scope: DeliveryScope::Unscoped {
                        generation: client.generation,
                        requires_auth: true,
                    },
                })
                .is_ok()
        });
    }

    fn next_id(&self) -> String {
        format!("ws-{}", self.next_client_id.fetch_add(1, Ordering::SeqCst))
    }

    /// Drive one upgraded socket to completion.
    pub async fn serve_connection<S>(self: &Arc<Self>, stream: S) -> Result<(), WsError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let mut stream = stream;
        let mut shutdown = self.shutdown_receiver();
        if self.is_stopped() {
            let response = rejection_response(503, "Service Unavailable", "gateway shutting down");
            let _ =
                tokio::time::timeout(self.config.handshake_timeout, stream.write_all(&response))
                    .await;
            return Ok(());
        }
        let request = tokio::select! {
            result = tokio::time::timeout(self.config.handshake_timeout, read_handshake(&mut stream)) =>
                result.map_err(|_| WsError::Protocol("handshake timed out".into()))??,
            _ = shutdown.recv() => return Ok(()),
        };
        let (response, accepted) = match negotiate_handshake(&request, &self.config.path) {
            HandshakeOutcome::Accepted { accept_key } => {
                (switching_protocols_response(&accept_key), true)
            }
            HandshakeOutcome::Rejected {
                status,
                reason,
                body,
            } => (rejection_response(status, reason, &body), false),
        };
        let write_response = async {
            stream.write_all(&response).await?;
            stream.flush().await
        };
        tokio::select! {
            result = tokio::time::timeout(self.config.handshake_timeout, write_response) =>
                result.map_err(|_| WsError::Protocol("handshake write timed out".into()))??,
            _ = shutdown.recv() => return Ok(()),
        };
        if !accepted {
            return Ok(());
        }

        self.serve_upgraded_from(stream, request.bearer_token(), request.client_surface())
            .await
    }

    /// Drive a socket after the caller has validated and completed the HTTP upgrade.
    /// The caller must enforce the same handshake and path checks as `serve_connection`.
    pub async fn serve_upgraded<S>(
        self: &Arc<Self>,
        stream: S,
        token: Option<String>,
    ) -> Result<(), WsError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        self.serve_upgraded_from(stream, token, "unknown").await
    }

    /// `serve_upgraded` for a socket that named its client app (`HandshakeRequest::client_surface`).
    pub async fn serve_upgraded_from<S>(
        self: &Arc<Self>,
        stream: S,
        token: Option<String>,
        surface: &'static str,
    ) -> Result<(), WsError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let mut shutdown = self.shutdown_receiver();
        if self.is_stopped() {
            return Ok(());
        }
        let (mut reader, mut writer) = tokio::io::split(stream);
        let client_id = self.next_id();
        let (outbound, mut outbound_rx) = mpsc::channel(self.config.outbound_capacity);
        let mut disconnected = self.register(&client_id, surface, outbound);
        let guard = ClientGuard {
            hub: Arc::clone(self),
            id: client_id.clone(),
        };

        let authenticated = if let Some(token) = token.as_deref() {
            match self.login(&client_id, token).await {
                Login::Admitted(_) => true,
                Login::Denied(_) => false,
                Login::Superseded => return Ok(()),
            }
        } else {
            false
        };
        if token.is_some() && !authenticated {
            // Do not distinguish a revoked user from a bad credential.
            let response = error_envelope(Some(""), "UNAUTHORIZED", AUTH_FAILED);
            let text = serde_json::to_string(&response).unwrap_or_else(|_| "{}".into());
            let sent = tokio::select! {
                result = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_frame(&mut writer, OpCode::Text, text.as_bytes())) => matches!(result, Ok(Ok(()))),
                _ = shutdown.recv() => false,
                _ = &mut disconnected => false,
            };
            if sent {
                tokio::select! {
                    _ = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_close(&mut writer, CLOSE_UNAUTHORIZED, "Unauthorized")) => {},
                    _ = shutdown.recv() => {},
                    _ = &mut disconnected => {},
                }
            }
            return Ok(());
        }

        let _ = self.send_to_client(
            &client_id,
            envelope(
                "session.created",
                Some(""),
                json!({ "clientId": client_id, "authenticated": authenticated }),
            ),
        );

        if self.is_stopped() {
            let _ = tokio::time::timeout(
                CLOSE_WRITE_TIMEOUT,
                write_close(&mut writer, CLOSE_GOING_AWAY, "gateway shutting down"),
            )
            .await;
            return Ok(());
        }
        let mut heartbeat = tokio::time::interval(self.config.heartbeat_interval);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        heartbeat.tick().await; // first tick completes immediately
        let mut last_pong = Instant::now();
        let mut fragmented = None;

        'connection: loop {
            // Keep a partially read frame alive while handling outbound and timer events.
            let frame = {
                let read = read_frame_inner(
                    &mut reader,
                    self.config.max_message_bytes,
                    true,
                    &mut fragmented,
                );
                tokio::pin!(read);
                loop {
                    tokio::select! {
                            _ = &mut disconnected => break 'connection,
                            frame = &mut read => break frame,
                    message = outbound_rx.recv() => {
                        let Some(message) = message else { break 'connection; };
                        if !self.may_deliver_with_session_authority(&client_id, &message.scope).await { continue; }
                        let text = serde_json::to_string(&message.value).unwrap_or_else(|_| "{}".into());
                        if tokio::select! { result = write_frame(&mut writer, OpCode::Text, text.as_bytes()) => result.is_err(), _ = shutdown.recv() => true, _ = &mut disconnected => true } {
                            break 'connection;
                        }
                    }
                    _ = heartbeat.tick() => {
                        if last_pong.elapsed() > self.config.heartbeat_timeout {
                            // TS terminates the socket when a pong is missing.
                            break 'connection;
                        }
                        if tokio::select! { result = write_frame(&mut writer, OpCode::Ping, &[]) => result.is_err(), _ = shutdown.recv() => true, _ = &mut disconnected => true } {
                            break 'connection;
                        }
                    }
                    message = shutdown.recv() => {
                        let reason = message.unwrap_or_else(|_| "gateway shutting down".into());
                        tokio::select! { _ = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_close(&mut writer, CLOSE_GOING_AWAY, &reason)) => {}, _ = &mut disconnected => {} }
                        break 'connection;
                    }
                        }
                }
            };
            let Some(frame) = frame? else { break };
            match frame.opcode {
                OpCode::Close => {
                    tokio::select! { _ = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_close(&mut writer, frame.close_code().unwrap_or(1000), "")) => {}, _ = shutdown.recv() => {}, _ = &mut disconnected => {} }
                    break;
                }
                OpCode::Ping => {
                    tokio::select! { result = write_frame(&mut writer, OpCode::Pong, &frame.payload) => result?, _ = shutdown.recv() => break, _ = &mut disconnected => break };
                }
                OpCode::Pong => last_pong = Instant::now(),
                OpCode::Text | OpCode::Binary => {
                    let Some(text) = frame.text() else {
                        let _ = self.send_to_client(
                            &client_id,
                            error_envelope(
                                None,
                                "INVALID_MESSAGE",
                                "binary frames are not supported",
                            ),
                        );
                        continue;
                    };
                    let handled = tokio::select! {
                        result = handle_message(self, &client_id, text) => result,
                        message = shutdown.recv() => {
                            let reason = message.unwrap_or_else(|_| "gateway shutting down".into());
                            tokio::select! {
                                _ = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_close(&mut writer, CLOSE_GOING_AWAY, &reason)) => {},
                                _ = &mut disconnected => {},
                            }
                            break 'connection;
                        }
                        _ = &mut disconnected => break 'connection,
                    };
                    match handled {
                        Ok(Disposition::Continue) => {}
                        Ok(Disposition::Close {
                            code,
                            reason,
                            response,
                        }) => {
                            if let Some(response) = response {
                                let text = serde_json::to_string(&response)
                                    .unwrap_or_else(|_| "{}".into());
                                let sent = tokio::select! {
                                    result = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_frame(&mut writer, OpCode::Text, text.as_bytes())) => matches!(result, Ok(Ok(()))),
                                    _ = shutdown.recv() => false,
                                    _ = &mut disconnected => false,
                                };
                                if !sent {
                                    break;
                                }
                            }
                            tokio::select! { _ = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_close(&mut writer, code, &reason)) => {}, _ = shutdown.recv() => {}, _ = &mut disconnected => {} }
                            break;
                        }
                        Err(error) => {
                            tokio::select! { _ = tokio::time::timeout(CLOSE_WRITE_TIMEOUT, write_close(&mut writer, 1011, "internal error")) => {}, _ = shutdown.recv() => {}, _ = &mut disconnected => {} }
                            let _ = error;
                            break;
                        }
                    }
                }
                OpCode::Continuation => unreachable!("reassembled by read_frame"),
            }
        }

        if self.node_connection_revoked(&client_id) {
            let _ = tokio::time::timeout(
                CLOSE_WRITE_TIMEOUT,
                write_close(&mut writer, CLOSE_UNAUTHORIZED, "Node credential revoked"),
            )
            .await;
        }
        drop(guard);
        let _ = tokio::time::timeout(Duration::from_secs(5), writer.shutdown()).await;
        Ok(())
    }
}

struct ClientGuard {
    hub: Arc<WsHub>,
    id: String,
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.hub.unregister(&self.id);
    }
}

enum Disposition {
    Continue,
    Close {
        code: u16,
        reason: String,
        response: Option<Value>,
    },
}

fn message_type(value: &Value) -> Option<&str> {
    value.get("type").and_then(Value::as_str)
}

fn message_payload(value: &Value) -> Value {
    value.get("payload").cloned().unwrap_or(Value::Null)
}

fn session_of(value: &Value) -> Option<String> {
    value
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(|id| id.to_string())
}

fn subscription_key(payload: &Value) -> Option<String> {
    let resource = payload
        .get("resource")
        .or_else(|| payload.get("channel"))
        .or_else(|| payload.get("topic"))
        .and_then(Value::as_str)?;
    if resource.is_empty() || payload.get("id").is_some() {
        None
    } else {
        Some(resource.to_string())
    }
}

/// Reference error envelope that carries only a human message and no machine
/// code. The TypeScript control plane uses this shape for parse failures,
/// unknown message types and unknown resources.
fn error_message(session_id: Option<&str>, message: &str) -> Value {
    envelope(
        "error",
        Some(session_id.unwrap_or("")),
        json!({ "message": message }),
    )
}

/// The authenticated user and connection generation of a client whose credential is current.
fn current_identity(hub: &WsHub, client_id: &str) -> Option<(String, u64)> {
    let inner = hub.inner.lock().expect("hub state");
    inner.clients.get(client_id).and_then(|client| {
        if WsHub::credential_current(client) {
            client.user_id.clone().map(|user| (user, client.generation))
        } else {
            None
        }
    })
}

#[derive(Clone)]
struct SnapshotSocket {
    user: String,
    generation: u64,
    sender: mpsc::Sender<OutboundMessage>,
}

impl SnapshotSocket {
    fn current(hub: &WsHub, client_id: &str) -> Option<Self> {
        let inner = hub.inner.lock().expect("hub state");
        let client = inner
            .clients
            .get(client_id)
            .filter(|c| c.node.is_none() && WsHub::credential_current(c))?;
        Some(Self {
            user: client.user_id.clone()?,
            generation: client.generation,
            sender: client.outbound.clone(),
        })
    }

    fn matches(&self, client: &ClientEntry) -> bool {
        client.node.is_none()
            && client.outbound.same_channel(&self.sender)
            && client.generation == self.generation
            && WsHub::credential_current(client)
            && client.user_id.as_deref() == Some(&self.user)
    }
}

/// Publish current question identities in order with the live registry events.
async fn send_pending_question_snapshot(
    hub: &WsHub,
    client_id: &str,
    questions: &crate::services::input_requests::UserQuestionService,
) {
    let Some(socket) = SnapshotSocket::current(hub, client_id) else {
        return;
    };
    let deadline = tokio::time::Instant::now() + RECONNECT_SNAPSHOT_TIMEOUT;
    let mut checked_sessions = HashMap::new();
    while tokio::time::Instant::now() < deadline {
        let unchecked_sessions: HashSet<_> = {
            let mut inner = hub.inner.lock().expect("hub state");
            let Some(client) = inner
                .clients
                .get(client_id)
                .filter(|client| socket.matches(client))
            else {
                return;
            };

            // Live events take this same hub lock when they enqueue. The registry
            // releases its lock before observers call into the hub.
            let pending = questions.owned_pending_identities(&socket.user);
            let unchecked = pending
                .iter()
                .filter(|(_, session)| !checked_sessions.contains_key(session))
                .map(|(_, session)| session.clone())
                .collect::<HashSet<_>>();
            if unchecked.is_empty() {
                let mut requests = Vec::new();
                let mut session_ids = HashSet::new();
                for (id, session) in pending {
                    if checked_sessions[&session] {
                        requests.push(json!({"id": id, "sessionId": session}));
                        session_ids.insert(session);
                    }
                }
                let message = OutboundMessage {
                    value: envelope(
                        "user-question.pending-snapshot",
                        Some(""),
                        json!({"requests": requests}),
                    ),
                    scope: DeliveryScope::OwnerSessions {
                        user_id: socket.user,
                        session_ids: session_ids.into_iter().collect(),
                        generation: socket.generation,
                    },
                };
                if client.outbound.try_send(message).is_err() {
                    inner.clients.remove(client_id);
                }
                return;
            }
            unchecked
        };

        // New questions can arrive while these lookups run. Recheck the pending
        // IDs under the hub lock, with one permission check per distinct session.
        for session in unchecked_sessions {
            let scope = DeliveryScope::OwnerSessions {
                user_id: socket.user.clone(),
                session_ids: vec![session.clone()],
                generation: socket.generation,
            };
            let mut allowed = hub.authorized(&scope);
            if allowed && let Some(authority) = &hub.config.session_authority {
                let Ok(owned) = tokio::time::timeout_at(
                    deadline,
                    authority.session_owned(&socket.user, &session),
                )
                .await
                else {
                    return;
                };
                allowed = owned;
            }
            checked_sessions.insert(session, allowed);
        }
    }
}

/// Replay the owner's notification read states and unscoped deliveries upon subscription.
async fn send_chat_notification_snapshot(
    hub: &Arc<WsHub>,
    client_id: &str,
    authority: &crate::ws_user_authority::WsUserAuthority,
) {
    let Some(socket) = SnapshotSocket::current(hub, client_id) else {
        return;
    };
    let hub = Arc::downgrade(hub);
    let client_id = client_id.to_owned();
    // An already running SQLite job can outlive a cancelled subscription.
    let (request, _subscription) = oneshot::channel::<()>();
    authority
        .publish_notification_snapshot(socket.user.clone(), move |snapshot, deadline| {
            let Some(hub) = hub.upgrade() else { return };
            let session_ids = snapshot.notifications.iter()
                .filter_map(|state| state["sessionId"].as_str().map(str::to_owned))
                .collect();
            let value = envelope(
                "notification.snapshot",
                Some(""),
                json!({ "notifications": snapshot.notifications, "deliveries": snapshot.deliveries }),
            );
            let scope = DeliveryScope::OwnerSessions {
                user_id: socket.user.clone(),
                session_ids,
                generation: socket.generation,
            };
            let mut inner = hub.inner.lock().expect("hub state");
            if let Some(client) = inner.clients.get(&client_id)
                && socket.matches(client)
                && !request.is_closed()
                && tokio::time::Instant::now() < deadline
            {
                WsHub::enqueue_client(&mut inner, &client_id, value, scope);
            }
        })
        .await;
}

/// `resource.subscribe` of `root:/session-wait`: every open wait of a chat the user can
/// access (`ws.ts` `session-wait.snapshot`).
async fn send_session_wait_snapshot(
    hub: &Arc<WsHub>,
    client_id: &str,
    waits: &crate::runtime::session_waits_host::SessionWaits,
) {
    let Some(socket) = SnapshotSocket::current(hub, client_id) else {
        return;
    };
    let deadline = Instant::now() + RECONNECT_SNAPSHOT_TIMEOUT;
    let mut checked = HashMap::<String, bool>::new();
    while Instant::now() < deadline {
        let snapshot = waits.request_snapshot({
            let hub = Arc::downgrade(hub);
            let client_id = client_id.to_owned();
            let socket = socket.clone();
            let checked = checked.clone();
            move |pending| {
                let pending: Vec<_> = pending
                    .into_iter()
                    .map(|wait| (String::from_utf16_lossy(&wait.session_id.0), wait))
                    .collect();
                let unchecked: HashSet<_> = pending
                    .iter()
                    .filter(|(session, _)| !checked.contains_key(session))
                    .map(|(session, _)| session.clone())
                    .collect();
                if !unchecked.is_empty() {
                    return unchecked;
                }
                let Some(hub) = hub.upgrade() else {
                    return unchecked;
                };
                let mut session_ids = HashSet::new();
                let visible: Vec<_> = pending
                    .into_iter()
                    .filter_map(|(session, wait)| {
                        checked[&session].then(|| {
                            session_ids.insert(session);
                            wait
                        })
                    })
                    .collect();
                let message = OutboundMessage {
                    value: envelope(
                        "session-wait.snapshot",
                        Some(""),
                        json!({ "waits": visible }),
                    ),
                    scope: DeliveryScope::OwnerSessions {
                        user_id: socket.user.clone(),
                        session_ids: session_ids.into_iter().collect(),
                        generation: socket.generation,
                    },
                };
                let mut inner = hub.inner.lock().expect("hub state");
                if let Some(client) = inner.clients.get(client_id.as_str())
                    && socket.matches(client)
                    && Instant::now() < deadline
                    && client.outbound.try_send(message).is_err()
                {
                    inner.clients.remove(client_id.as_str());
                }
                unchecked
            }
        });
        let Some(snapshot) = snapshot else {
            return;
        };
        let Ok(Ok(unchecked)) = tokio::time::timeout_at(deadline.into(), snapshot).await else {
            return;
        };
        if unchecked.is_empty() {
            return;
        }
        for session in unchecked {
            let scope = DeliveryScope::OwnerSessions {
                user_id: socket.user.clone(),
                session_ids: vec![session.clone()],
                generation: socket.generation,
            };
            let mut permitted = (hub.config.authorizer.is_some()
                || hub.config.session_authority.is_some())
                && hub.authorized(&scope);
            if permitted && let Some(authority) = &hub.config.session_authority {
                let lookup = authority.session_owned(&socket.user, &session);
                let Ok(owned) = tokio::time::timeout_at(deadline.into(), lookup).await else {
                    return;
                };
                permitted = owned;
            }
            checked.insert(session, permitted);
        }
    }
}

/// Clear the user's exact notification and notify their authorized clients.
async fn read_notification(
    hub: &Arc<WsHub>,
    client_id: &str,
    session: Option<&Value>,
    payload: &Value,
) {
    let deny = |code: &str| {
        let bound = hub.session_binding(client_id);
        let _ = hub.send_to_client(
            client_id,
            error_envelope(Some(bound.as_deref().unwrap_or("")), code, ACCESS_REQUIRED),
        );
    };
    let session = match session {
        None => "",
        Some(value) => match value.as_str() {
            Some(session) if session.encode_utf16().count() <= 256 => session,
            _ => {
                deny("BAD_REQUEST");
                return;
            }
        },
    };
    let Some(id) = payload["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.encode_utf16().count() <= 512)
    else {
        deny("BAD_REQUEST");
        return;
    };
    let Some((user, _)) = current_identity(hub, client_id) else {
        deny("SESSION_FORBIDDEN");
        return;
    };
    if !session.is_empty() {
        if !hub.clear_chat_notification(&user, session, id).await {
            deny("SESSION_FORBIDDEN");
        }
        return;
    }
    let Some(authority) = &hub.config.session_authority else {
        deny("SESSION_FORBIDDEN");
        return;
    };
    let hub = hub.clone();
    authority
        .read_user_notification(user, id.to_owned(), move |owner, receipt| {
            hub.publish_notification_cleared(&owner, "", receipt);
        })
        .await;
}

/// The current share for a signaling payload's `sessionId` (`screenShareSessionLookup`).
fn share_for(hub: &WsHub, payload: &Value) -> Option<Value> {
    let id = payload
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?;
    hub.config.screen_shares.as_ref()?.lock().ok()?.session(id)
}

/// The sender's user and announced device, if its credential is current.
fn share_sender(hub: &WsHub, client_id: &str) -> Option<(String, Option<String>)> {
    let inner = hub.inner.lock().expect("hub state");
    let client = inner
        .clients
        .get(client_id)
        .filter(|client| WsHub::credential_current(client) && client.node.is_none())?;
    Some((client.user_id.clone()?, client.device_id.clone()))
}

/// `ws.ts` `canAccessShare` for a sender: a share without a chat is open to any
/// authenticated client; a chat-owned share requires that chat. Without an access
/// authority a chat-owned share is refused, as `canAccessSession?.() === true` is.
async fn may_access_share(hub: &WsHub, user_id: &str, share: &Value) -> bool {
    let Some(chat) = share
        .get("chatId")
        .and_then(Value::as_str)
        .filter(|chat| !chat.is_empty())
    else {
        return true;
    };
    let (authorizer, authority) = (&hub.config.authorizer, &hub.config.session_authority);
    if authorizer.is_none() && authority.is_none() {
        return false;
    }
    if let Some(authorizer) = authorizer
        && !authorizer
            .can_access_session(user_id, chat)
            .unwrap_or(false)
    {
        return false;
    }
    match authority {
        Some(authority) => authority.session_owned(user_id, chat).await,
        None => true,
    }
}

/// `ws.ts` `relayShareSignal`: SDP and ICE only between the approved, active members of
/// one share, each addressed to exactly the peer it names.
async fn relay_share_signal(hub: &WsHub, client_id: &str, kind: &str, payload: Value) {
    use crate::services::screen_share_signaling::{ShareSignalKind, authorize_share_signal};
    let signal = match kind {
        "screen-share:offer" => ShareSignalKind::Offer,
        "screen-share:answer" => ShareSignalKind::Answer,
        _ => ShareSignalKind::IceCandidate,
    };
    let (Some(share), Some((user_id, Some(device)))) =
        (share_for(hub, &payload), share_sender(hub, client_id))
    else {
        return;
    };
    if !may_access_share(hub, &user_id, &share).await {
        return;
    }
    let mut members: Vec<String> = share["viewers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|viewer| viewer["deviceId"].as_str().map(str::to_owned))
        .collect();
    members.extend(share["hostDeviceId"].as_str().map(str::to_owned));
    members.sort();
    members.dedup();
    for recipient in members {
        if authorize_share_signal(
            Some(&share),
            Some(&device),
            Some(&recipient),
            signal,
            &payload,
        ) {
            hub.send_to_share_device(&recipient, None, &share, kind, payload.clone());
        }
    }
}

/// `ws.ts` `screen-share:start-request`: a viewer of an active share asks its host to
/// (re)start capture. Only the share's own fields are relayed, never the caller's.
async fn request_share_start(hub: &WsHub, client_id: &str, payload: Value) {
    let (Some(share), Some((user_id, Some(device)))) =
        (share_for(hub, &payload), share_sender(hub, client_id))
    else {
        return;
    };
    let host = share["hostDeviceId"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let is_viewer = share["viewers"]
        .as_array()
        .is_some_and(|viewers| viewers.iter().any(|v| v["deviceId"] == device.as_str()));
    if share["status"] != "sharing"
        || payload.get("hostDeviceId").and_then(Value::as_str) != Some(host.as_str())
        || !is_viewer
        || !may_access_share(hub, &user_id, &share).await
    {
        return;
    }
    let denied = match hub.config.nodes.clone() {
        Some(nodes) => {
            let node = host.clone();
            tokio::task::spawn_blocking(move || {
                nodes.permission_denied(&node, NodeCapability::Screen)
            })
            .await
            .unwrap_or_else(|error| Some(error.to_string()))
        }
        None => Some(format!("permission_denied: node {host} not granted screen")),
    };
    let id = share["id"].as_str().unwrap_or_default();
    if let Some(error) = denied {
        let _ = hub.send_to_client(
            client_id,
            envelope(
                "screen-share:start-error",
                Some(id),
                json!({"error": error, "hostDeviceId": host}),
            ),
        );
        return;
    }
    let require_consent = share["chatId"]
        .as_str()
        .is_some_and(|chat| !chat.is_empty())
        || share["initiatedBy"] == "agent"
        || share["pendingApproval"] == true;
    hub.send_to_share_device(
        &host,
        Some(&device),
        &share,
        "screen-share:start-request",
        json!({
            "sessionId": id, "hostDeviceId": host, "viewerDeviceIds": [device],
            "chatId": share["chatId"], "nodeId": share["nodeId"], "initiatedBy": share["initiatedBy"],
            "requireConsent": require_consent, "reason": share["reason"],
        }),
    );
}

/// `ws.ts` `screen-share:stop-request`: the host device ends its own share.
async fn request_share_stop(hub: &WsHub, client_id: &str, payload: Value) {
    let (Some(share), Some((user_id, Some(device)))) =
        (share_for(hub, &payload), share_sender(hub, client_id))
    else {
        return;
    };
    if share["hostDeviceId"] != device.as_str() || !may_access_share(hub, &user_id, &share).await {
        return;
    }
    let Some(shares) = hub.config.screen_shares.as_ref() else {
        return;
    };
    let stopped = match shares.lock() {
        Ok(mut service) => service.stop_session(share["id"].as_str()),
        Err(_) => return,
    };
    if !stopped.is_null() {
        hub.broadcast_screen_share_state(&stopped);
        if let (Some(control), Some(id)) = (&hub.config.screen_control, stopped["id"].as_str()) {
            let control = control.clone();
            let id = id.to_owned();
            // This socket may carry the reply to the teardown request.
            tokio::task::spawn_blocking(move || control.stop_for_share(&id));
        }
    }
}

async fn update_ui_state(hub: &WsHub, client_id: &str, payload: Value) {
    let binding = {
        let inner = hub.inner.lock().expect("hub state");
        inner.clients.get(client_id).and_then(|client| {
            if !WsHub::credential_current(client) {
                return None;
            }
            Some((client.user_id.clone()?, client.session_id.clone()?))
        })
    };
    let Some((owner, session_id)) = binding else {
        return;
    };
    if payload["sessionId"]
        .as_str()
        .is_some_and(|target| !target.is_empty() && target != session_id)
    {
        let _ = hub.send_to_client(
            client_id,
            error_envelope(
                Some(&session_id),
                "SESSION_SCOPE_MISMATCH",
                "UI state target does not match the subscribed session",
            ),
        );
        return;
    }
    let Some(key) = payload["key"].as_str().filter(|key| !key.is_empty()) else {
        return;
    };
    let Some(authority) = &hub.config.session_authority else {
        return;
    };
    let value = payload["value"].clone();
    let runtime_mode_sync = hub.config.runtime_mode_sync.clone();
    match authority
        .write_ui_state(
            owner.clone(),
            session_id.clone(),
            key.to_owned(),
            value.clone(),
            move |session, key, value| {
                if key == "chat.providerRuntimeMode"
                    && let Some(sync) = runtime_mode_sync
                    && let Ok(mode) = serde_json::from_value(value.clone())
                {
                    sync(session, mode);
                }
            },
        )
        .await
    {
        Ok(Some(stored)) => {
            if crate::routes::terminal_chat::selection::affects_selection(key) {
                let _ = hub.chat_selection_changes.send(session_id.clone());
            }
            hub.broadcast_to_session_excluding(
                &session_id,
                "ui.state-sync",
                json!({"key": key, "value": stored}),
                (stored == value).then_some(client_id),
            );
            if matches!(key, "queued_messages" | "queued_thread_messages")
                && let Some(chat) = hub
                    .config
                    .queued_chat
                    .as_ref()
                    .and_then(std::sync::Weak::upgrade)
            {
                if key == "queued_messages" {
                    chat.drain_queued_soon(&owner, &session_id);
                } else {
                    chat.drain_queued_threads_soon(&owner, &session_id);
                }
            }
        }
        Ok(None) => {}
        Err(_) => eprintln!("[ws] failed to persist UI state"),
    }
}

/// Single denial text emitted by the reference `denyControl` helper for every
/// machine code (`UNAUTHORIZED`, `TERMINAL_FORBIDDEN`, ...).
const ACCESS_REQUIRED: &str = "Authentication or access required";

/// Reference literal from `authenticateClient`'s catch block in `ws.ts`; sent
/// with machine code `UNAUTHORIZED` immediately before `ws.close(4001)`.
const AUTH_FAILED: &str = "Authentication failed";

/// Reference `case "subscribe"` / `case "resource.subscribe"` gate in `ws.ts`:
/// `if (!client.authenticated) { send({ message: "Must authenticate before
/// subscribing", code: "UNAUTHORIZED" }) }` — a distinct text from the
/// `denyControl` helper, and sent without closing the socket.
///
/// Retained for provenance only: `ws.ts:416` short-circuits every
/// non-`authenticate` message from an unauthenticated client through
/// `denyControl` before dispatch, so the per-case literals at `ws.ts:496`
/// and `ws.ts:535` are unreachable on the wire.
#[allow(dead_code)]
const SUBSCRIBE_AUTH_REQUIRED: &str = "Must authenticate before subscribing";

async fn handle_message(
    hub: &Arc<WsHub>,
    client_id: &str,
    text: &str,
) -> Result<Disposition, WsError> {
    let parsed: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(_error) => {
            let _ = hub.send_to_client(
                client_id,
                error_message(hub.session_binding(client_id).as_deref(), "Invalid JSON"),
            );
            return Ok(Disposition::Continue);
        }
    };
    let kind = message_type(&parsed);
    let session = session_of(&parsed);
    let payload = message_payload(&parsed);

    if kind == Some("authenticate") {
        let token = parsed
            .get("token")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if token.is_empty() {
            return Ok(Disposition::Continue);
        }
        return Ok(match hub.login(client_id, token).await {
            Login::Admitted(user) => {
                let _ = hub.send_to_client(
                    client_id,
                    envelope(
                        "session.created",
                        Some(""),
                        json!({ "authenticated": true, "userId": user }),
                    ),
                );
                Disposition::Continue
            }
            Login::Superseded => Disposition::Continue,
            Login::Denied(bound) => Disposition::Close {
                code: CLOSE_UNAUTHORIZED,
                reason: "Unauthorized".into(),
                response: Some(error_envelope(
                    bound.as_deref(),
                    "UNAUTHORIZED",
                    AUTH_FAILED,
                )),
            },
        });
    }

    if !hub.authorize_control(client_id).await {
        return Ok(Disposition::Continue);
    }

    // Paired sockets can identify their node. They never enter user dispatch.
    if let Some(current) = hub.current_node(client_id).await {
        if current && matches!(kind, Some("node.hello" | "fs.register-node")) {
            handle_paired_node_registration(
                hub,
                client_id,
                kind == Some("fs.register-node"),
                parsed.get("payload").cloned().unwrap_or_default(),
            )
            .await;
        } else if current
            && let Some(
                response_type @ ("fs.roots-response" | "fs.browse-response" | "fs.op-response"),
            ) = kind
        {
            if let Some(payload) = parsed.get("payload") {
                hub.receive_filesystem_read(client_id, response_type, payload)
                    .await;
            }
        } else if current && kind == Some("node.update-response") {
            if let Some(payload) = parsed.get("payload") {
                hub.receive_node_update(client_id, payload).await;
            }
        } else if current
            && matches!(
                kind,
                Some("terminal.op-response" | "tool.op-response" | "provider.op-response")
            )
        {
            if let (Some(op_kind), Some(payload)) = (
                kind.and_then(RemoteOpKind::from_response),
                parsed.get("payload"),
            ) {
                hub.receive_remote_op_response(client_id, op_kind, payload)
                    .await;
            }
        } else if current && kind == Some("tool.op-output") {
            if let Some(payload) = parsed.get("payload") {
                hub.receive_tool_op_output(client_id, payload).await;
            }
        } else if current && kind == Some("terminal.output") {
            if let Some(payload) = parsed.get("payload") {
                hub.receive_remote_terminal_event(client_id, payload, false)
                    .await;
            }
        } else if current && kind == Some("terminal.exit") {
            if let Some(payload) = parsed.get("payload") {
                hub.receive_remote_terminal_event(client_id, payload, true)
                    .await;
            }
        } else if current && kind == Some("tool.background-complete") {
            if let Some(payload) = parsed.get("payload") {
                hub.receive_remote_tool_background_complete(client_id, payload)
                    .await;
            }
        } else if current && kind == Some("provider.event") {
            if let Some(payload) = parsed.get("payload") {
                hub.receive_remote_provider_event(client_id, payload).await;
            }
        } else {
            let _ = hub.send_to_client(
                client_id,
                error_envelope(None, "FORBIDDEN", "Node message not supported"),
            );
        }
        return Ok(Disposition::Continue);
    }

    // Reference default arm: bodies without `type` interpolate `undefined`, and
    // unimplemented types are reported here, i.e. only after the gates above.
    let kind = kind.unwrap_or("undefined");

    match kind {
        "node.hello" if parsed.pointer("/payload/pairCredential") == Some(&Value::Bool(true)) => {
            handle_paired_node_registration(hub, client_id, false, parsed["payload"].clone()).await;
        }
        "subscribe" => {
            let device_id = parsed
                .get("deviceId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty());
            if hub
                .bind_browser_subscription(client_id, session.as_deref(), device_id)
                .await
            {
                let _ = hub.send_to_client(
                    client_id,
                    envelope(
                        "session.created",
                        Some(session.as_deref().unwrap_or("")),
                        json!({"subscribed": true}),
                    ),
                );
                if let Some(session_id) = session.as_deref() {
                    hub.send_subscription_snapshots(client_id, session_id).await;
                }
            } else {
                let _ = hub.send_to_client(
                    client_id,
                    error_envelope(
                        session.as_deref(),
                        "SESSION_FORBIDDEN",
                        "Session not found or access denied",
                    ),
                );
            }
        }
        "ui.state" => update_ui_state(hub, client_id, payload).await,
        "architecture.render-result" => {
            hub.receive_architecture_render_result(client_id, &payload);
        }
        "messenger.register" => {
            if let Some(messenger) = hub.config.messenger.clone() {
                let user_id = {
                    let inner = hub.inner.lock().expect("hub state");
                    inner.clients.get(client_id).and_then(|c| c.user_id.clone())
                };
                if let Some(user_id) = user_id {
                    if payload.get("enabled") == Some(&Value::Bool(true)) {
                        let cid_active = client_id.to_owned();
                        let hub_active = Arc::downgrade(hub);
                        let cid_send = client_id.to_owned();
                        let hub_send = Arc::downgrade(hub);
                        messenger.register(
                            client_id.to_owned(),
                            crate::services::messenger_bridge::BrowserClient {
                                user_id,
                                active: Arc::new(move || {
                                    Ok(hub_active.upgrade().is_some_and(|h| {
                                        h.inner
                                            .lock()
                                            .expect("hub state")
                                            .clients
                                            .contains_key(&cid_active)
                                    }))
                                }),
                                send: Arc::new(move |request| {
                                    let Some(h) = hub_send.upgrade() else {
                                        return Err("hub stopped".into());
                                    };
                                    let value =
                                        serde_json::to_value(request).map_err(|e| e.to_string())?;
                                    if h.send_to_client(
                                        &cid_send,
                                        envelope("messenger.request", Some(""), value),
                                    ) {
                                        Ok(())
                                    } else {
                                        Err("client disconnected".into())
                                    }
                                }),
                            },
                        );
                    } else {
                        messenger.unregister(client_id);
                    }
                }
            }
        }
        "messenger.result" => {
            if let Some(messenger) = hub.config.messenger.clone() {
                let user_id = {
                    let inner = hub.inner.lock().expect("hub state");
                    inner.clients.get(client_id).and_then(|c| c.user_id.clone())
                };
                if let (Some(user_id), Some(request_id), Some(result)) = (
                    user_id,
                    payload.get("requestId").and_then(Value::as_str),
                    payload.get("result"),
                ) {
                    messenger.complete(client_id, &user_id, request_id, result);
                }
            }
        }
        "screen-share:offer" | "screen-share:answer" | "screen-share:ice-candidate" => {
            relay_share_signal(hub, client_id, kind, payload).await;
        }
        "screen-share:start-request" => request_share_start(hub, client_id, payload).await,
        "screen-share:stop-request" => request_share_stop(hub, client_id, payload).await,
        "notification.read" => {
            read_notification(hub, client_id, parsed.get("sessionId"), &payload).await;
        }
        "resource.subscribe" => {
            let resource = payload
                .get("resource")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            if resource == "root:/chat-notifications"
                && let Some(authority) = hub.config.session_authority.clone()
            {
                send_chat_notification_snapshot(hub, client_id, &authority).await;
            } else if resource == "root:/session-wait"
                && let Some(waits) = hub.config.session_waits.clone()
            {
                send_session_wait_snapshot(hub, client_id, &waits).await;
            } else if resource == "root:/nodes" {
                hub.send_node_registry_snapshot(client_id);
            } else if resource == "root:/agent-control" {
                hub.send_agent_control_snapshot(client_id).await;
            } else if resource == "root:/threads" {
                hub.send_thread_registry_snapshot(client_id).await;
            } else if resource == "root:/streaming-sessions" {
                hub.send_streaming_snapshot(client_id).await;
            } else if resource == "root:/surfaces" {
                hub.send_surface_registry_snapshot(client_id).await;
            } else if resource == "root:/browser" {
                hub.send_browser_snapshot(client_id, session.as_deref())
                    .await;
            } else if resource == "root:/pending-consents"
                && let Some(consent) = &hub.config.pending_consents
            {
                let Some(socket) = SnapshotSocket::current(hub, client_id) else {
                    return Ok(Disposition::Continue);
                };
                // Serialize the snapshot with bridge delivery. A bounded timeout
                // prevents slow ownership checks from stalling event delivery.
                let snapshot = tokio::time::timeout(RECONNECT_SNAPSHOT_TIMEOUT, async {
                    let _order = hub.consent_order.lock().await;
                    if !hub
                        .inner
                        .lock()
                        .expect("hub state")
                        .clients
                        .get(client_id)
                        .is_some_and(|client| socket.matches(client))
                    {
                        return Ok::<(), ()>(());
                    }
                    let user = &socket.user;
                    let generation = socket.generation;
                    let identities = consent.pending_snapshot().map_err(|_| ())?;
                    let mut requests = Vec::new();
                    let mut session_ids = Vec::new();
                    #[derive(serde::Serialize)]
                    struct PendingConsent {
                        #[serde(flatten)]
                        request: crate::security::consent_manager::ConsentRequest,
                        #[serde(
                            rename = "originSessionId",
                            skip_serializing_if = "Option::is_none"
                        )]
                        origin_session_id: Option<String>,
                    }
                    struct Budget(usize);
                    impl std::io::Write for Budget {
                        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                            self.0 = self
                                .0
                                .checked_sub(data.len())
                                .ok_or_else(|| std::io::Error::other("snapshot too large"))?;
                            Ok(data.len())
                        }
                        fn flush(&mut self) -> std::io::Result<()> {
                            Ok(())
                        }
                    }
                    let mut budget = Budget(1024 * 1024);
                    let mut checked = std::collections::HashMap::new();
                    for identity in identities {
                        let (permitted, origin) = if let Some(result) =
                            checked.get(&identity.session_id)
                        {
                            result
                        } else {
                            let result = if is_virtual_consent_session(&identity.session_id) {
                                let owner = match &hub.config.session_authority {
                                    Some(authority) => {
                                        authority.virtual_consent_owner(&identity.session_id).await
                                    }
                                    None => None,
                                };
                                match owner {
                                    Some(owner) if &owner.user_id == user => {
                                        (true, owner.origin_session_id)
                                    }
                                    _ => (false, None),
                                }
                            } else {
                                let scope = DeliveryScope::ConsentSessions {
                                    user_id: user.clone(),
                                    session_ids: vec![identity.session_id.clone()],
                                    generation,
                                };
                                let mut permitted = hub.authorized(&scope);
                                if permitted && let Some(authority) = &hub.config.session_authority
                                {
                                    permitted =
                                        authority.session_owned(user, &identity.session_id).await;
                                }
                                (permitted, None)
                            };
                            if result.0 {
                                session_ids.push(identity.session_id.clone());
                            }
                            checked.entry(identity.session_id.clone()).or_insert(result)
                        };
                        if !permitted {
                            continue;
                        }
                        if let Some(request) = consent.get_request(&identity.id) {
                            let request = request.snapshot();
                            if request.status
                                != crate::security::consent_manager::ConsentStatus::Pending
                            {
                                continue;
                            }
                            let request = PendingConsent {
                                request,
                                origin_session_id: origin.clone(),
                            };
                            serde_json::to_writer(&mut budget, &request).map_err(|_| ())?;
                            requests.push(request);
                        }
                    }
                    let mut inner = hub.inner.lock().expect("hub state");
                    if let Some(client) = inner.clients.get(client_id)
                        && socket.matches(client)
                    {
                        let result = client.outbound.try_send(OutboundMessage {
                            value: envelope(
                                "consent.pending-snapshot",
                                Some(""),
                                json!({"requests": requests}),
                            ),
                            scope: DeliveryScope::ConsentSessions {
                                user_id: user.clone(),
                                session_ids,
                                generation,
                            },
                        });
                        if result.is_err() {
                            inner.clients.remove(client_id);
                        }
                    }
                    Ok(())
                })
                .await;
                if !matches!(snapshot, Ok(Ok(()))) {
                    let mut inner = hub.inner.lock().expect("hub state");
                    if inner
                        .clients
                        .get(client_id)
                        .is_some_and(|client| socket.matches(client))
                    {
                        inner.clients.remove(client_id);
                    }
                }
            } else if resource == "root:/pending-questions"
                && let Some(questions) = &hub.config.questions
            {
                send_pending_question_snapshot(hub, client_id, questions).await;
            } else {
                let _ = hub.send_to_client(
                    client_id,
                    error_message(session.as_deref(), &format!("Unknown resource: {resource}")),
                );
            }
        }
        "terminal.subscribe" => {
            let id = parsed
                .get("terminalId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty());
            if let Some(id) = id {
                let ack = envelope(
                    "surface.connected",
                    session.as_deref(),
                    json!({"terminalId": id, "subscribed": true}),
                );
                match hub.config.terminal_replay.clone() {
                    Some(replay) => {
                        let range = TerminalReplayRange::from_message(&parsed);
                        let options = TerminalViewerOptions::from_message(&parsed);
                        replay.subscribe_with_options(hub, client_id, id, range, options, ack);
                    }
                    None => {
                        hub.subscribe_terminal_with_ack(client_id, id, ack);
                    }
                }
            }
        }
        "terminal.unsubscribe" => {
            if let Some(id) = parsed.get("terminalId").and_then(Value::as_str) {
                hub.unsubscribe_terminal(client_id, id);
                if let Some(replay) = &hub.config.terminal_replay {
                    replay.unsubscribe_viewer(hub, client_id, id);
                }
            }
        }
        "terminal.credit" => {
            let terminal_id = parsed
                .get("terminalId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty());
            let bytes = parsed
                .get("bytes")
                .and_then(Value::as_u64)
                .filter(|v| *v > 0)
                .map(|v| v.min(u64::from(u32::MAX)) as u32);
            if let (Some(id), Some(bytes), Some(replay)) =
                (terminal_id, bytes, hub.config.terminal_replay.clone())
            {
                let subscribed = {
                    let inner = hub.inner.lock().expect("hub state");
                    inner
                        .clients
                        .get(client_id)
                        .is_some_and(|c| WsHub::credential_current(c) && c.terminals.contains(id))
                };
                if subscribed {
                    replay.add_credit(hub, client_id, id, bytes);
                }
            }
        }
        "terminal.claim-size" => {
            let terminal_id = parsed
                .get("terminalId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned);
            let user = {
                let inner = hub.inner.lock().expect("hub state");
                inner
                    .clients
                    .get(client_id)
                    .filter(|c| WsHub::credential_current(c))
                    .and_then(|c| c.user_id.clone())
            };
            if let (Some(terminal_id), Some(user), Some(replay), Some(terminals)) = (
                terminal_id,
                user,
                hub.config.terminal_replay.clone(),
                hub.config.terminals.clone(),
            ) {
                let dim = |k: &str| {
                    parsed
                        .get(k)
                        .and_then(Value::as_u64)
                        .filter(|v| *v > 0)
                        .map(|v| v.min(u64::from(u16::MAX)) as u16)
                };
                let size = dim("cols").zip(dim("rows"));
                if let Some((cols, rows)) = replay.claim_size(hub, client_id, &terminal_id, size) {
                    let _ = tokio::task::spawn_blocking(move || {
                        terminals.resize(&user, &terminal_id, cols, rows)
                    })
                    .await;
                }
            }
        }
        "terminal.input" | "terminal.resize" => {
            let terminal_id = parsed
                .get("terminalId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned);
            let user = {
                let inner = hub.inner.lock().expect("hub state");
                inner
                    .clients
                    .get(client_id)
                    .filter(|client| WsHub::credential_current(client))
                    .and_then(|client| client.user_id.clone())
            };
            if let (Some(terminal_id), Some(user), Some(terminals)) =
                (terminal_id, user, hub.config.terminals.clone())
            {
                let dimension = |name: &str| {
                    parsed
                        .get(name)
                        .and_then(Value::as_u64)
                        .filter(|value| *value > 0)
                        .map(|value| value.min(u64::from(u16::MAX)) as u16)
                };
                let input = (kind == "terminal.input")
                    .then(|| {
                        parsed
                            .get("data")
                            .and_then(Value::as_str)
                            .filter(|data| !data.is_empty())
                            .map(str::to_owned)
                    })
                    .flatten();
                let size = dimension("cols").zip(dimension("rows"));
                let is_input = kind == "terminal.input";
                let automatic = parsed.get("automatic") == Some(&Value::Bool(true));
                let mut pending_leader_resize: Option<(u16, u16)> = None;
                let mut allow_resize = true;
                if let Some(replay) = &hub.config.terminal_replay {
                    if is_input && input.is_some() {
                        pending_leader_resize =
                            replay.note_input(hub, client_id, &terminal_id, automatic);
                    } else if !is_input
                        && let Some((cols, rows)) = size
                    {
                        allow_resize = replay.arbitrate_resize(client_id, &terminal_id, cols, rows);
                    }
                }
                if (is_input && input.is_some()) || (!is_input && size.is_some() && allow_resize) {
                    let result = tokio::task::spawn_blocking(move || match (input, size) {
                        (Some(data), _) => {
                            if let Some((cols, rows)) = pending_leader_resize {
                                let _ = terminals.resize(&user, &terminal_id, cols, rows);
                            }
                            terminals.write(&user, &terminal_id, &data)
                        }
                        (None, Some((cols, rows))) => {
                            terminals.resize(&user, &terminal_id, cols, rows)
                        }
                        (None, None) => Ok(()),
                    })
                    .await;
                    match result {
                        Ok(Err(error)) => eprintln!("[ws] {kind} refused: {error}"),
                        Err(error) => eprintln!("[ws] {kind} task failed: {error}"),
                        Ok(Ok(())) => {}
                    }
                }
            }
        }
        "consent.approve" | "consent.reject" => {
            let approve = kind == "consent.approve";
            let request_id = parsed
                .get("requestId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty());
            let reason = parsed
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let user = {
                let inner = hub.inner.lock().expect("hub state");
                inner
                    .clients
                    .get(client_id)
                    .filter(|client| WsHub::credential_current(client))
                    .and_then(|client| client.user_id.clone())
            };
            if let (Some(request_id), Some(user), Some(consent)) =
                (request_id, user, hub.config.consent.clone())
            {
                let request_id = request_id.to_owned();
                let decided = tokio::task::spawn_blocking(move || {
                    consent.decide(&user, &request_id, approve, reason)
                })
                .await;
                if let Ok(Err(error)) = decided {
                    eprintln!("ws consent decision failed: {error}");
                }
            }
        }
        "nodes.list" | "nodes.get" | "nodes.update-permissions" | "nodes.forget" => {
            handle_node_message(hub, client_id, kind, &parsed, &payload).await;
        }
        "resource.unsubscribe" => {
            // Reference handling is bookkeeping only: it sends no acknowledgement.
            if let Some(key) = subscription_key(&payload) {
                hub.unsubscribe(client_id, &key);
            }
        }
        "ui.client.register" => {
            let auth_info = {
                let inner = hub.inner.lock().expect("hub state");
                inner
                    .clients
                    .get(client_id)
                    .filter(|c| WsHub::credential_current(c))
                    .and_then(|c| c.user_id.clone().map(|u| (u, c.surface)))
            };
            if let Some((user_id, surface_str)) = auth_info {
                let caps: crate::runtime::ui_control::UiClientCapabilities =
                    serde_json::from_value(payload.clone()).unwrap_or_default();
                let fallback = crate::runtime::ui_control::UiSurface::parse(surface_str)
                    .unwrap_or(crate::runtime::ui_control::UiSurface::Web);
                let weak_hub = Arc::downgrade(hub);
                let cid = client_id.to_owned();
                let summary = hub.ui_control.register_client(
                    client_id.to_owned(),
                    user_id,
                    fallback,
                    caps,
                    Arc::new(move |req_payload| {
                        let Some(h) = weak_hub.upgrade() else {
                            return false;
                        };
                        h.send_to_client(
                            &cid,
                            envelope("ui.control.request", None, req_payload),
                        )
                    }),
                );
                let _ = hub.send_to_client(
                    client_id,
                    envelope("ui.client.registered", session.as_deref(), json!(summary)),
                );
            }
        }
        "ui.client.state" => {
            let user_id = {
                let inner = hub.inner.lock().expect("hub state");
                inner
                    .clients
                    .get(client_id)
                    .filter(|c| WsHub::credential_current(c))
                    .and_then(|c| c.user_id.clone())
            };
            if let Some(user_id) = user_id
                && let Ok(next) = serde_json::from_value::<crate::runtime::ui_control::UiClientState>(payload.clone())
            {
                hub.ui_control.update_state(client_id, &user_id, next);
            }
        }
        "ui.control.response" => {
            let user_id = {
                let inner = hub.inner.lock().expect("hub state");
                inner
                    .clients
                    .get(client_id)
                    .filter(|c| WsHub::credential_current(c))
                    .and_then(|c| c.user_id.clone())
            };
            if let Some(user_id) = user_id
                && let Some(req_id) = payload.get("requestId").and_then(Value::as_str)
            {
                let outcome = if let Some(err) = payload
                    .get("error")
                    .and_then(Value::as_str)
                    .filter(|e| !e.is_empty())
                {
                    Err(err.to_owned())
                } else {
                    Ok(payload.get("data").cloned().unwrap_or(Value::Null))
                };
                hub.ui_control
                    .complete_response(client_id, &user_id, req_id, outcome);
            }
        }
        "ui.control.takeover" => {
            let user_id = {
                let inner = hub.inner.lock().expect("hub state");
                inner
                    .clients
                    .get(client_id)
                    .filter(|c| WsHub::credential_current(c))
                    .and_then(|c| c.user_id.clone())
            };
            if let Some(user_id) = user_id {
                hub.ui_control.user_takeover(client_id, &user_id);
            }
        }
        other => {
            // The reference reports unimplemented types from its default arm, i.e.
            // only after the authority gates above have passed.
            let _ = hub.send_to_client(
                client_id,
                error_message(
                    session.as_deref(),
                    &format!("Unknown message type: {other}"),
                ),
            );
        }
    }
    Ok(Disposition::Continue)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairedNodeHello {
    id: String,
    name: Option<Value>,
    platform: NodePlatform,
    role: Option<NodeRole>,
    protocol_version: Option<f64>,
    app_version: Option<Value>,
    capabilities: Option<CapabilityUpdate>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilesystemRegistrationPayload {
    providers: Option<Vec<String>>,
    provider_statuses: Option<Vec<Value>>,
    confirm_registration: Option<bool>,
}

async fn handle_paired_node_registration(
    hub: &Arc<WsHub>,
    client_id: &str,
    filesystem: bool,
    payload: Value,
) {
    let Some(nodes) = hub.config.nodes.clone() else {
        return;
    };
    let (authority, paired_node_id, generation) = {
        let inner = hub.inner.lock().expect("hub state");
        let Some(client) = inner
            .clients
            .get(client_id)
            .filter(|c| WsHub::credential_current(c))
        else {
            return;
        };
        let (user_id, credential, paired_node_id) = match &client.node {
            Some((token, identity)) => (
                identity.user_id.clone(),
                Some(token.clone()),
                Some(identity.node_id.clone()),
            ),
            None if !filesystem && payload["pairCredential"] == true => {
                let Some(user_id) = client.user_id.clone() else {
                    return;
                };
                (user_id, None, None)
            }
            None => return,
        };
        (
            NodeRegistrationAuthority {
                user_id,
                credential,
                expires_at: client.expires_at,
            },
            paired_node_id,
            client.generation,
        )
    };
    let forbidden = || {
        let _ = hub.send_to_client(
            client_id,
            error_envelope(Some(""), "NODE_FORBIDDEN", ACCESS_REQUIRED),
        );
    };
    let id = payload
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if id.is_empty()
        || id == GATEWAY_NODE_ID
        || paired_node_id
            .as_deref()
            .is_some_and(|paired_id| id != paired_id)
    {
        forbidden();
        return;
    }
    let hello: PairedNodeHello = match serde::Deserialize::deserialize(&payload) {
        Ok(hello) => hello,
        Err(_) => {
            let _ = hub.send_to_client(
                client_id,
                error_message(
                    Some(""),
                    if filesystem {
                        "Invalid fs.register-node payload"
                    } else {
                        "Invalid node.hello payload"
                    },
                ),
            );
            return;
        }
    };
    let registration_error = |id: &str, name: &str, code: &str| {
        let _ = hub.send_to_client(
            client_id,
            envelope(
                "node.registration",
                Some(""),
                json!({"id": id, "name": name, "ok": false, "code": code}),
            ),
        );
    };
    let name = normalize_device_name(
        hello
            .name
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    if !is_allowed_device_name(&name) {
        registration_error(&hello.id, &name, "INVALID_DEVICE_NAME");
        return;
    }
    let role = hello.role.unwrap_or(NodeRole::Remote);
    if role == NodeRole::Gateway {
        forbidden();
        return;
    }
    static APP_VERSION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$").expect("node app version")
    });
    let app_version = hello
        .app_version
        .as_ref()
        .and_then(Value::as_str)
        .filter(|version| APP_VERSION.is_match(version))
        .map(str::to_owned);
    let mut node = UpsertNodeInput {
        id: hello.id.clone(),
        name: name.clone(),
        platform: hello.platform,
        role,
        client_id: client_id.to_owned(),
        is_gateway: Some(false),
        protocol_version: Some(
            hello
                .protocol_version
                .unwrap_or(f64::from(NODE_PROTOCOL_VERSION)),
        ),
        app_version,
        capabilities: hello.capabilities,
    };
    let filesystem_registration: Option<FilesystemRegistrationPayload> = if filesystem {
        let Ok(registration) = serde_json::from_value::<FilesystemRegistrationPayload>(payload)
        else {
            registration_error(&hello.id, &name, "DEVICE_REGISTRATION_FAILED");
            return;
        };
        let Some(existing) = nodes.paired_node(&hello.id, client_id) else {
            forbidden();
            return;
        };
        // Both clients send hello first. Keep its reserved identity and merge only filesystem
        // capabilities, so a filesystem registration cannot downgrade the desktop role.
        if node.name != existing.name || node.platform != existing.platform {
            registration_error(&hello.id, &name, "DEVICE_REGISTRATION_FAILED");
            return;
        }
        node.role = existing.role;
        node.protocol_version = Some(existing.protocol_version);
        node.app_version = existing.app_version;
        let mut surfaces = existing.capabilities.surfaces;
        if !surfaces.contains(&NodeSurfaceType::Filesystem) {
            surfaces.push(NodeSurfaceType::Filesystem);
        }
        node.capabilities = Some(CapabilityUpdate {
            providers: registration.providers.clone(),
            surfaces: Some(surfaces),
            ..Default::default()
        });
        Some(registration)
    } else {
        None
    };
    let confirm = filesystem_registration
        .as_ref()
        .and_then(|registration| registration.confirm_registration)
        .unwrap_or(false);
    let owner = authority.user_id.clone();
    let registered_filesystem = filesystem_registration
        .as_ref()
        .zip(authority.credential.as_ref())
        .map(|(registration, token)| FilesystemRegistration {
            owner: owner.clone(),
            credential_hash: node_credentials::digest(token),
            providers: registration.providers.clone(),
            provider_statuses: registration.provider_statuses.clone(),
        });
    let publication_hub = hub.clone();
    let publication_nodes = nodes.clone();
    let reservation_nodes = nodes.clone();
    let result = tokio::task::spawn_blocking(move || {
        reservation_nodes.register_paired(
            authority,
            node,
            filesystem,
            Box::new(move |node, issued| {
                let mut inner = publication_hub.inner.lock().expect("hub state");
                if inner.stopped
                    || !inner.clients.get(&node.client_id).is_some_and(|client| {
                        WsHub::credential_current(client)
                            && client.generation == generation
                            && client.node.is_some() == issued.is_none()
                    })
                    || (filesystem && !publication_nodes.is_registered_socket(&node.id, &node.client_id))
                {
                    return false;
                }
                let client_id = node.client_id.clone();
                if let Some(credential) = issued {
                    let client = inner.clients.get_mut(&client_id).expect("validated client");
                    // Fence queued user events and drop every user binding before becoming a node.
                    client.generation = client.generation.wrapping_add(1);
                    client.user_id = None;
                    client.session_id = None;
                    client.subscriptions.clear();
                    client.terminals.clear();
                    client.expires_at = u64::MAX;
                    client.node = Some((credential.clone(), node_credentials::NodeIdentity {
                        node_id: node.id.clone(), user_id: owner.clone(),
                    }));
                    let scope = DeliveryScope::Unscoped {
                        generation: client.generation,
                        requires_auth: true,
                    };
                    if !WsHub::enqueue_client(
                        &mut inner,
                        &client_id,
                        envelope("node.credential", Some(""), json!({"nodeId":node.id, "credential":credential})),
                        scope,
                    ) {
                        return false;
                    }
                }
                let Some(node) = publication_nodes.publish_paired(node, registered_filesystem) else {
                    return false;
                };
                WsHub::invalidate_device_terminals(&mut inner, &node.id, Some(&client_id));
                inner.node_updates.retain(|_, pending| {
                    pending.socket.node_id != node.id || pending.socket.client_id == client_id
                });
                inner.filesystem_reads.retain(|_, pending| {
                    pending.socket.node_id != node.id || pending.socket.client_id == client_id
                });
                inner.remote_background.retain(|_, pending| {
                    pending.socket.node_id != node.id || pending.socket.client_id == client_id
                });
                inner.remote_ops.retain(|_, pending| {
                    pending.socket.node_id != node.id || pending.socket.client_id == client_id
                });
                if let Some(registration) = filesystem_registration {
                    WsHub::enqueue_node_event(
                        &mut inner,
                        envelope("fs.node-registered", Some(""), json!({
                            "nodeId": node.id,
                            "name": node.name,
                            "platform": node.platform,
                            "providers": node.capabilities.providers,
                            "providerStatuses": registration.provider_statuses.unwrap_or_default(),
                        })),
                        Some(&owner),
                    );
                }
                WsHub::enqueue_node_event(
                    &mut inner,
                    envelope("node.updated", Some(""), json!(node)),
                    filesystem.then_some(owner.as_str()),
                );
                true
            }),
        )
    })
    .await;
    match result {
        Ok(Ok(true)) => {
            if confirm {
                let _ = hub.send_to_client(
                    client_id,
                    envelope(
                        "node.registration",
                        Some(""),
                        json!({"id": hello.id, "name": name, "ok": true}),
                    ),
                );
            }
            broadcast_node_permissions(
                hub,
                tokio::task::spawn_blocking(move || nodes.snapshot()).await,
            );
        }
        Ok(Ok(false)) => {}
        Ok(Err("NODE_FORBIDDEN")) => forbidden(),
        Ok(Err(code)) => registration_error(&hello.id, &name, code),
        Err(_) => registration_error(&hello.id, &name, "DEVICE_REGISTRATION_FAILED"),
    }
}

/// `nodes.list`, `nodes.get`, `nodes.update-permissions` and `nodes.forget`, mirroring the reference
/// cases and the `canAccessNode` gate that runs ahead of the two mutations. Replies carry the
/// socket's bound session, like every other reference reply; a granted change is broadcast to every
/// user socket as `nodes.permissions`.
async fn handle_node_message(
    hub: &Arc<WsHub>,
    client_id: &str,
    kind: &str,
    parsed: &Value,
    payload: &Value,
) {
    let bound = hub.session_binding(client_id);
    let session = Some(bound.as_deref().unwrap_or(""));
    let request_id = if matches!(kind, "nodes.update-permissions" | "nodes.forget") {
        payload.get("requestId").and_then(Value::as_str)
    } else {
        None
    };
    let fail = |code: &str, message: &str| {
        let mut reply = error_envelope(session, code, message);
        if let Some(id) = request_id {
            reply["payload"]["requestId"] = json!(id);
        }
        let _ = hub.send_to_client(client_id, reply);
    };
    let acknowledge_save = || {
        if let Some(id) = request_id {
            let _ = hub.send_to_client(
                client_id,
                envelope(
                    "nodes.permissions.saved",
                    session,
                    json!({ "requestId": id }),
                ),
            );
        }
    };
    let user = {
        let inner = hub.inner.lock().expect("hub state");
        inner
            .clients
            .get(client_id)
            .filter(|client| WsHub::credential_current(client))
            .and_then(|client| client.user_id.clone())
    };
    let nodes = hub.config.nodes.clone();
    // The reference reads `(msg.payload ?? msg)` for the access gate and for the grants, and
    // `msg.payload` alone for `nodes.get` and the body of `nodes.forget`.
    let payload_or_message = if payload.is_null() { parsed } else { payload };

    if matches!(kind, "nodes.update-permissions" | "nodes.forget") {
        let id = payload_or_message
            .get("nodeId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let allowed = match (&nodes, user, id) {
            (Some(nodes), Some(user), Some(id)) => {
                let nodes = nodes.clone();
                tokio::task::spawn_blocking(move || nodes.can_access(&user, &id))
                    .await
                    .unwrap_or(false)
            }
            _ => false,
        };
        if !allowed {
            fail("NODE_FORBIDDEN", ACCESS_REQUIRED);
            return;
        }
    }
    let Some(nodes) = nodes else { return };
    let snapshot = {
        let nodes = nodes.clone();
        move || {
            let nodes = nodes.clone();
            async move { tokio::task::spawn_blocking(move || nodes.snapshot()).await }
        }
    };
    let permissions =
        |nodes: Vec<Value>| envelope("nodes.permissions", session, json!({ "nodes": nodes }));
    let node_id = |value: &Value| {
        value
            .get("nodeId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
    };

    match kind {
        "nodes.list" => match snapshot().await {
            Ok(Ok(nodes)) => {
                let _ = hub.send_to_client(client_id, permissions(nodes));
            }
            _ => fail("NODES_UNAVAILABLE", "Node registry unavailable"),
        },
        "nodes.get" => {
            let Some(id) = node_id(payload) else {
                fail("BAD_REQUEST", "nodes.get requires nodeId");
                return;
            };
            match snapshot().await {
                Ok(Ok(nodes)) => {
                    let found: Vec<Value> = nodes
                        .into_iter()
                        .filter(|node| node.get("id").and_then(Value::as_str) == Some(id.as_str()))
                        .take(1)
                        .collect();
                    let _ = hub.send_to_client(client_id, permissions(found));
                }
                _ => fail("NODES_UNAVAILABLE", "Node registry unavailable"),
            }
        }
        "nodes.update-permissions" => {
            let Some(id) = node_id(payload_or_message) else {
                fail(
                    "BAD_REQUEST",
                    "nodes.update-permissions requires nodeId and grants",
                );
                return;
            };
            // `typeof grants === "object"` admits arrays, whose keys are their indices.
            let grants: Map<String, Value> = match payload_or_message.get("grants") {
                Some(Value::Object(map)) => map.clone(),
                Some(Value::Array(items)) => items
                    .iter()
                    .enumerate()
                    .map(|(index, value)| (index.to_string(), value.clone()))
                    .collect(),
                _ => {
                    fail(
                        "BAD_REQUEST",
                        "nodes.update-permissions requires nodeId and grants",
                    );
                    return;
                }
            };
            // Reject unknown capabilities instead of silently persisting typos.
            if let Some(invalid) = grants
                .keys()
                .find(|key| crate::services::node_permissions::NodeCapability::parse(key).is_none())
            {
                fail("BAD_REQUEST", &format!("Unknown capability: {invalid}"));
                return;
            }
            let updated = {
                let nodes = nodes.clone();
                let hub = hub.clone();
                tokio::task::spawn_blocking(move || {
                    let node_id = id.clone();
                    nodes.update_permissions(
                        &id,
                        &grants,
                        Box::new(move |capability| {
                            let mut inner = hub.inner.lock().expect("hub state");
                            for client in inner.clients.values_mut().filter(|c| {
                                c.node
                                    .as_ref()
                                    .is_some_and(|(_, identity)| identity.node_id == node_id)
                            }) {
                                let epoch = client.device_epochs.entry(capability).or_default();
                                *epoch = epoch.wrapping_add(1);
                            }
                            if capability == NodeCapability::Terminal {
                                WsHub::invalidate_device_terminals(&mut inner, &node_id, None);
                                inner
                                    .remote_background
                                    .retain(|_, job| job.socket.node_id != node_id);
                            }
                            match capability {
                                NodeCapability::Update => inner
                                    .node_updates
                                    .retain(|_, pending| pending.socket.node_id != node_id),
                                NodeCapability::Filesystem => {
                                    for (_, pending) in inner
                                        .filesystem_reads
                                        .extract_if(|_, pending| pending.socket.node_id == node_id)
                                    {
                                        let _ = pending
                                            .reply
                                            .send(Err(FilesystemRequestError::Permission));
                                    }
                                    for (_, pending) in inner.remote_ops.extract_if(|_, pending| {
                                        pending.socket.node_id == node_id
                                            && pending.capability
                                                == Some(NodeCapability::Filesystem)
                                    }) {
                                        let _ = pending
                                            .reply
                                            .send(Err(FilesystemRequestError::Permission));
                                    }
                                }
                                other => {
                                    for (_, pending) in inner.remote_ops.extract_if(|_, pending| {
                                        pending.socket.node_id == node_id
                                            && pending.capability == Some(other)
                                    }) {
                                        let _ = pending
                                            .reply
                                            .send(Err(FilesystemRequestError::Permission));
                                    }
                                }
                            }
                        }),
                    )
                })
                .await
            };
            if !matches!(updated, Ok(Ok(()))) {
                fail("NODES_UNAVAILABLE", "Node registry unavailable");
                return;
            }
            broadcast_node_permissions(hub, snapshot().await);
            acknowledge_save();
        }
        _ => {
            let Some(id) = node_id(payload) else {
                fail("BAD_REQUEST", "nodes.forget requires nodeId");
                return;
            };
            let forgotten = {
                let nodes = nodes.clone();
                tokio::task::spawn_blocking(move || nodes.forget(&id)).await
            };
            match forgotten {
                Ok(Ok(NodeForget::Online)) => {
                    fail("NODE_ONLINE", "Disconnect this node before forgetting it");
                }
                Ok(Ok(NodeForget::NotFound)) => fail("NOT_FOUND", "Node not found"),
                Ok(Ok(NodeForget::Forgotten)) => {
                    broadcast_node_permissions(hub, snapshot().await);
                    acknowledge_save();
                }
                _ => fail("NODES_UNAVAILABLE", "Node registry unavailable"),
            }
        }
    }
}

/// Mirror of `broadcastNodePermissions`: the current snapshot to every user socket.
fn broadcast_node_permissions(
    hub: &Arc<WsHub>,
    snapshot: Result<Result<Vec<Value>, String>, tokio::task::JoinError>,
) {
    if let Ok(Ok(nodes)) = snapshot {
        hub.broadcast_all("nodes.permissions", json!({ "nodes": nodes }));
    }
}

impl WsControlPlane for WsHub {
    fn proxy_terminal_op<'a>(
        &'a self,
        node_id: &'a str,
        op: &'a str,
        args: Value,
        timeout: Duration,
    ) -> TerminalOpFuture<'a> {
        Box::pin(async move {
            if self.is_stopped() {
                return Err("gateway shutting down".into());
            }
            let mut shutdown = self.shutdown_receiver();
            if self.is_stopped() {
                return Err("gateway shutting down".into());
            }
            let dispatch = self.config.dispatcher.dispatch(node_id, op, args, timeout);
            tokio::select! {
                result = tokio::time::timeout(timeout, dispatch) => match result {
                    Ok(result) => result,
                    Err(_) => Err(format!("node operation {op} timed out after {}ms", timeout.as_millis())),
                },
                _ = shutdown.recv() => Err("gateway shutting down".into()),
            }
        })
    }

    fn send_terminal_op(&self, node_id: &str, op: &str, args: Value) -> Result<(), String> {
        if self.is_stopped() {
            return Err("gateway shutting down".into());
        }
        let dispatcher = Arc::clone(&self.config.dispatcher);
        let node_id = node_id.to_string();
        let op = op.to_string();
        let timeout = self.config.terminal_op_timeout;
        let mut shutdown = self.shutdown_receiver();
        if self.is_stopped() {
            return Err("gateway shutting down".into());
        }
        tokio::spawn(async move {
            tokio::select! {
                _ = tokio::time::timeout(timeout, dispatcher.dispatch(&node_id, &op, args, timeout)) => {},
                _ = shutdown.recv() => {},
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_identity(user: &str) -> WsIdentity {
        WsIdentity {
            user_id: user.into(),
            session_id: None,
            expires_at: u64::MAX,
        }
    }

    fn register_browser(hub: &WsHub, id: &str, user: &str) -> mpsc::Receiver<OutboundMessage> {
        let (tx, rx) = mpsc::channel(8);
        hub.register(id, "unknown", tx);
        hub.authenticate_client(id, test_identity(user));
        rx
    }

    #[test]
    fn ui_commands_follow_the_owner_and_current_chat_binding() {
        let hub = WsHub::new(WsHubConfig::default());
        let mut unbound = register_browser(&hub, "unbound", "alice");
        let mut selected = register_browser(&hub, "selected", "alice");
        let mut other = register_browser(&hub, "other", "alice");
        let foreign = register_browser(&hub, "foreign", "bob");
        assert!(hub.bind_session("selected", "first"));
        assert!(hub.bind_session("other", "second"));

        hub.send_ui_command("alice", Some("first"), json!({"view":"files"}));
        let queued = selected.try_recv().unwrap();
        assert_eq!(queued.value["sessionId"], "first");
        assert_eq!(queued.value, unbound.try_recv().unwrap().value);
        assert!(other.is_empty() && foreign.is_empty());
        assert!(hub.may_deliver("selected", &queued.scope));
        assert!(hub.bind_session("selected", "second"));
        assert!(!hub.may_deliver("selected", &queued.scope));

        hub.send_ui_command("alice", None, json!({}));
        let all = unbound.try_recv().unwrap();
        assert_eq!(all.value["sessionId"], "");
        assert_eq!(all.value, selected.try_recv().unwrap().value);
        assert_eq!(all.value, other.try_recv().unwrap().value);
        assert!(foreign.is_empty());
        hub.authenticate_client("unbound", test_identity("bob"));
        assert!(!hub.may_deliver("unbound", &all.scope));
    }

    fn pending_paired_steer(message: &str) -> PendingPairedSteer {
        PendingPairedSteer {
            owner: "owner".into(),
            node: "paired".into(),
            thread_id: "thread".into(),
            provider_session: "provider-session".into(),
            message: message.into(),
            summary: message.into(),
            payload: json!({"text": message}),
        }
    }

    #[test]
    fn paired_steer_queue_drains_fifo_only_for_the_bound_session() {
        let hub = WsHub::new(WsHubConfig::default());
        assert_eq!(hub.queue_paired_steer(pending_paired_steer("first")), 1);
        assert_eq!(hub.queue_paired_steer(pending_paired_steer("second")), 2);
        assert_eq!(hub.pending_paired_steer_count("thread"), 2);

        assert!(
            hub.take_paired_steer("other-owner", "paired", "thread", "provider-session")
                .is_none()
        );
        assert!(
            hub.take_paired_steer("owner", "other-node", "thread", "provider-session")
                .is_none()
        );
        assert!(
            hub.take_paired_steer("owner", "paired", "thread", "other-session")
                .is_none()
        );
        assert_eq!(hub.pending_paired_steer_count("thread"), 2);

        let first = hub
            .take_paired_steer("owner", "paired", "thread", "provider-session")
            .expect("first queued steer");
        assert_eq!(first.message, "first");
        assert_eq!(hub.pending_paired_steer_count("thread"), 1);
        let second = hub
            .take_paired_steer("owner", "paired", "thread", "provider-session")
            .expect("second queued steer");
        assert_eq!(second.message, "second");
        assert_eq!(hub.pending_paired_steer_count("thread"), 0);

        hub.queue_paired_steer(pending_paired_steer("stopped"));
        let mut next = pending_paired_steer("keep");
        next.provider_session = "replacement".into();
        hub.queue_paired_steer(next.clone());
        hub.clear_paired_session_steers("owner", "paired", "thread", "provider-session");
        assert_eq!(hub.pending_paired_steer_count("thread"), 1);
        assert_eq!(
            hub.take_paired_steer("owner", "paired", "thread", "replacement"),
            Some(next)
        );

        hub.queue_paired_steer(pending_paired_steer("discard"));
        hub.clear_paired_steers("thread");
        assert_eq!(hub.pending_paired_steer_count("thread"), 0);
    }

    fn paired_fixture() -> (WsHubConfig, crate::db::worker::DatabaseWorker, String) {
        use std::num::NonZeroU16;
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE users(id TEXT PRIMARY KEY); INSERT INTO users VALUES('alice'); CREATE TABLE nodes(node_id TEXT PRIMARY KEY, user_id TEXT); INSERT INTO nodes VALUES('node', 'alice'); CREATE TABLE node_credentials(token_hash TEXT PRIMARY KEY, node_id TEXT, user_id TEXT, created_at TEXT);").unwrap();
        let token = crate::services::node_credentials::NodeCredentialsService::new(Some(&db))
            .issue("node", "alice")
            .unwrap()
            .unwrap();
        let worker =
            crate::db::worker::DatabaseWorker::new(db, NonZeroU16::new(1).unwrap()).unwrap();
        let authority =
            crate::ws_user_authority::WsUserAuthority::new(worker.clone(), Duration::from_secs(1));
        (
            WsHubConfig {
                session_authority: Some(Arc::new(authority)),
                ..Default::default()
            },
            worker,
            token,
        )
    }

    #[tokio::test]
    async fn paired_node_control_is_denied_and_revocation_is_rechecked() {
        let (config, worker, token) = paired_fixture();
        let hub = Arc::new(WsHub::new(config));
        let (tx, mut rx) = mpsc::channel(8);
        let _disconnect = hub.register("node-client", "unknown", tx);
        assert!(
            matches!(hub.login("node-client", &token).await, Login::Admitted(user) if user == "alice")
        );
        handle_message(&hub, "node-client", r#"{"type":"subscribe"}"#)
            .await
            .unwrap();
        let denied = rx.recv().await.unwrap();
        assert_eq!(denied.value["payload"]["code"], "FORBIDDEN");
        worker
            .run(|db| {
                db.execute("DELETE FROM node_credentials", [])?;
                Ok(())
            })
            .await
            .unwrap();
        handle_message(&hub, "node-client", r#"{"type":"subscribe"}"#)
            .await
            .unwrap();
        let denied = rx.recv().await.unwrap();
        assert_eq!(denied.value["payload"]["code"], "UNAUTHORIZED");
    }

    #[test]
    fn global_and_user_broadcasts_exclude_paired_nodes() {
        let hub = WsHub::new(WsHubConfig::default());
        let (user_tx, mut user_rx) = mpsc::channel(8);
        let (node_tx, mut node_rx) = mpsc::channel(8);
        let _user_disconnect = hub.register("user", "unknown", user_tx);
        let _node_disconnect = hub.register("node", "unknown", node_tx);
        hub.authenticate_client("user", test_identity("alice"));
        {
            let mut inner = hub.inner.lock().unwrap();
            let node = inner.clients.get_mut("node").unwrap();
            node.authenticated = true;
            node.node = Some((
                "credential".into(),
                crate::services::node_credentials::NodeIdentity {
                    node_id: "node".into(),
                    user_id: "alice".into(),
                },
            ));
        }
        assert_eq!(hub.broadcast_all("event", json!({})), 1);
        assert_eq!(hub.broadcast_to_user("alice", "event", json!({})), 1);
        assert!(user_rx.try_recv().is_ok());
        assert!(user_rx.try_recv().is_ok());
        assert!(node_rx.try_recv().is_err());
    }

    const SUBSCRIBE_PENDING_CONSENTS: &str =
        r#"{"type":"resource.subscribe","payload":{"resource":"root:/pending-consents"}}"#;

    fn snapshot_consent_request(session: &str) -> crate::security::consent_manager::RequestConsent {
        use crate::security::{
            consent_manager::{ConsentRequestPolicy, RequestConsent},
            contracts::Risk,
            tool_permissions::{ConsentLevel, PolicySource},
        };
        RequestConsent {
            action_id: session.into(),
            tool_name: "terminal.run".into(),
            summary: "test".into(),
            preview: Default::default(),
            risk: Risk::High,
            policy: ConsentRequestPolicy {
                consent_level: ConsentLevel::Always,
                description: "test".into(),
                known_tool: true,
                source: PolicySource::Profile,
            },
            session_id: session.into(),
            timeout_ms: None,
        }
    }

    #[tokio::test]
    async fn consent_snapshot_filters_sessions_and_revalidates_identity() {
        use crate::security::consent_manager::ConsentManager;
        struct Authority;
        impl WsAuthorizer for Authority {
            fn can_access_session(&self, user: &str, session: &str) -> Result<bool, String> {
                Ok((user == "alice" && session == "alice-session")
                    || (user == "bob" && session == "bob-session"))
            }
            fn can_access_resource(&self, _: &str, _: &str) -> Result<bool, String> {
                Ok(false)
            }
        }
        let consent = ConsentManager::default();
        let alice = consent
            .request_consent(snapshot_consent_request("alice-session"))
            .unwrap();
        let bob = consent
            .request_consent(snapshot_consent_request("bob-session"))
            .unwrap();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            pending_consents: Some(consent),
            authorizer: Some(Arc::new(Authority)),
            ..Default::default()
        }));
        let mut rx = register_snapshot_client(&hub);
        handle_message(&hub, "client", SUBSCRIBE_PENDING_CONSENTS)
            .await
            .unwrap();
        let snapshot = rx.try_recv().unwrap();
        assert_eq!(snapshot.value["type"], "consent.pending-snapshot");
        let requests = snapshot.value["payload"]["requests"].as_array().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["id"], alice.id);
        assert_ne!(requests[0]["id"], bob.id);
        assert!(hub.may_deliver("client", &snapshot.scope));
        hub.authenticate_client("client", test_identity("bob"));
        assert!(!hub.may_deliver("client", &snapshot.scope));
        handle_message(&hub, "client", SUBSCRIBE_PENDING_CONSENTS)
            .await
            .unwrap();
        let snapshot = rx.try_recv().unwrap();
        assert_eq!(
            snapshot.value["payload"]["requests"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(snapshot.value["payload"]["requests"][0]["id"], bob.id);
    }

    #[tokio::test]
    async fn consent_snapshot_stays_with_original_socket_during_lookup() {
        use crate::security::consent_manager::ConsentManager;
        use crate::ws_user_authority::WsUserAuthority;

        let db = snapshot_database();
        let consent = ConsentManager::default();
        let pending = consent
            .request_consent(snapshot_consent_request("first"))
            .unwrap();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            pending_consents: Some(consent),
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(5),
            ))),
            ..Default::default()
        }));
        let original = register_snapshot_client(&hub);
        let generation = SnapshotSocket::current(&hub, "client").unwrap().generation;
        let release = block_snapshot_database(&db).await;
        let subscription = handle_message(&hub, "client", SUBSCRIBE_PENDING_CONSENTS);
        tokio::pin!(subscription);
        wait_until_snapshot_lookup_is_queued(subscription.as_mut(), &db).await;

        let mut replacement = register_snapshot_client(&hub);
        assert_eq!(
            SnapshotSocket::current(&hub, "client").unwrap().generation,
            generation
        );
        release.send(()).unwrap();
        subscription.await.unwrap();
        assert!(original.is_empty());
        assert!(replacement.is_empty());

        handle_message(&hub, "client", SUBSCRIBE_PENDING_CONSENTS)
            .await
            .unwrap();
        let snapshot = replacement.try_recv().unwrap();
        assert_eq!(snapshot.value["type"], "consent.pending-snapshot");
        assert_eq!(snapshot.value["payload"]["requests"][0]["id"], pending.id);
        assert!(
            hub.may_deliver_with_session_authority("client", &snapshot.scope)
                .await
        );
    }

    #[tokio::test(start_paused = true)]
    async fn consent_snapshot_stays_with_original_credentials_and_socket_while_queued() {
        use crate::security::consent_manager::ConsentManager;

        let hub = Arc::new(WsHub::new(WsHubConfig {
            pending_consents: Some(ConsentManager::default()),
            ..Default::default()
        }));
        for timeout in [false, true] {
            for replace in [false, true] {
                let original = register_snapshot_client(&hub);
                let order = hub.consent_order.lock().await;
                let subscription = handle_message(&hub, "client", SUBSCRIBE_PENDING_CONSENTS);
                tokio::pin!(subscription);
                assert!(futures_util::poll!(&mut subscription).is_pending());

                let mut active = if replace {
                    let replacement = register_snapshot_client(&hub);
                    assert!(original.is_empty());
                    replacement
                } else {
                    hub.authenticate_client("client", test_identity("alice"));
                    original
                };

                if timeout {
                    tokio::time::advance(RECONNECT_SNAPSHOT_TIMEOUT).await;
                    subscription.await.unwrap();
                    drop(order);
                } else {
                    drop(order);
                    subscription.await.unwrap();
                }

                assert!(active.is_empty(), "timeout={timeout}, replace={replace}");
                handle_message(&hub, "client", SUBSCRIBE_PENDING_CONSENTS)
                    .await
                    .unwrap();
                assert_eq!(
                    active.try_recv().unwrap().value["type"],
                    "consent.pending-snapshot"
                );
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn consent_snapshot_timeout_retires_the_current_socket() {
        use crate::security::consent_manager::ConsentManager;

        let hub = Arc::new(WsHub::new(WsHubConfig {
            pending_consents: Some(ConsentManager::default()),
            ..Default::default()
        }));
        let mut original = register_snapshot_client(&hub);
        let _order = hub.consent_order.lock().await;
        let subscription = handle_message(&hub, "client", SUBSCRIBE_PENDING_CONSENTS);
        tokio::pin!(subscription);
        assert!(futures_util::poll!(&mut subscription).is_pending());
        tokio::time::advance(RECONNECT_SNAPSHOT_TIMEOUT).await;
        subscription.await.unwrap();

        assert!(!hub.has_authority("client"));
        assert!(matches!(
            original.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        ));
    }

    #[tokio::test]
    async fn question_snapshot_and_events_are_owner_scoped() {
        use crate::services::input_requests::{QuestionInput, UserQuestionService};
        let questions = UserQuestionService::default();
        let alice_request = questions.ask(QuestionInput {
            session_id: "alice-session".into(),
            user_id: Some("alice".into()),
            ..Default::default()
        });
        let _bob_request = questions.ask(QuestionInput {
            session_id: "bob-session".into(),
            user_id: Some("bob".into()),
            ..Default::default()
        });
        let _unowned_request = questions.ask(QuestionInput {
            session_id: "unowned".into(),
            ..Default::default()
        });
        let hub = Arc::new(WsHub::new(WsHubConfig {
            questions: Some(questions),
            ..Default::default()
        }));
        let mut alice_rx = register_browser(&hub, "alice-client", "alice");
        let mut bob_rx = register_browser(&hub, "bob-client", "bob");
        handle_message(&hub, "alice-client", SUBSCRIBE_PENDING_QUESTIONS)
            .await
            .unwrap();
        let snapshot = alice_rx.try_recv().unwrap();
        assert_eq!(snapshot.value["type"], "user-question.pending-snapshot");
        assert_eq!(
            snapshot.value["payload"]["requests"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            snapshot.value["payload"]["requests"][0]["id"],
            alice_request.id
        );
        assert_eq!(
            hub.broadcast_to_user_session(
                "alice",
                "alice-session",
                "user-question.requested",
                json!({"id":alice_request.id})
            ),
            1
        );
        let event = alice_rx.try_recv().unwrap();
        assert_eq!(event.value["sessionId"], "alice-session");
        assert!(hub.may_deliver("alice-client", &event.scope));
        assert!(bob_rx.try_recv().is_err());
        hub.authenticate_client("alice-client", test_identity("bob"));
        assert!(!hub.may_deliver("alice-client", &event.scope));
    }

    #[tokio::test]
    async fn consent_messages_decide_only_for_authenticated_clients() {
        use std::sync::Mutex;
        use std::sync::mpsc as std_mpsc;
        type DecisionCall = (String, String, bool, Option<String>);
        struct Recorder(Mutex<std_mpsc::Sender<DecisionCall>>);
        impl WsConsentControl for Recorder {
            fn decide(
                &self,
                user: &str,
                request_id: &str,
                approve: bool,
                reason: Option<String>,
            ) -> Result<bool, String> {
                let _ = self.0.lock().unwrap().send((
                    user.to_string(),
                    request_id.to_string(),
                    approve,
                    reason,
                ));
                Ok(true)
            }
        }
        let (calls_tx, calls_rx) = std_mpsc::channel();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            consent: Some(Arc::new(Recorder(Mutex::new(calls_tx)))),
            ..Default::default()
        }));
        let _rx = register_browser(&hub, "alice-client", "alice");
        let (anon_tx, _anon_rx) = mpsc::channel(8);
        hub.register("anon-client", "unknown", anon_tx);
        let wait = std::time::Duration::from_secs(5);
        handle_message(
            &hub,
            "alice-client",
            r#"{"type":"consent.approve","requestId":"req-1"}"#,
        )
        .await
        .unwrap();
        assert_eq!(
            calls_rx.recv_timeout(wait).unwrap(),
            ("alice".into(), "req-1".into(), true, None)
        );
        handle_message(
            &hub,
            "alice-client",
            r#"{"type":"consent.reject","requestId":"req-2","reason":"no"}"#,
        )
        .await
        .unwrap();
        assert_eq!(
            calls_rx.recv_timeout(wait).unwrap(),
            ("alice".into(), "req-2".into(), false, Some("no".into()))
        );
        // Missing request id and unauthenticated clients decide nothing.
        let _ = handle_message(
            &hub,
            "alice-client",
            r#"{"type":"consent.approve","payload":{}}"#,
        )
        .await;
        let _ = handle_message(
            &hub,
            "anon-client",
            r#"{"type":"consent.approve","requestId":"req-3"}"#,
        )
        .await;
        assert!(
            calls_rx
                .recv_timeout(std::time::Duration::from_millis(200))
                .is_err()
        );
    }

    #[tokio::test]
    async fn terminal_messages_forward_for_authenticated_clients_only() {
        use std::sync::Mutex;
        use std::sync::mpsc as std_mpsc;
        struct Recorder(Mutex<std_mpsc::Sender<String>>);
        impl WsTerminalControl for Recorder {
            fn write(&self, user: &str, id: &str, data: &str) -> Result<(), String> {
                let _ = self
                    .0
                    .lock()
                    .unwrap()
                    .send(format!("write {user} {id} {data}"));
                Ok(())
            }
            fn resize(&self, user: &str, id: &str, cols: u16, rows: u16) -> Result<(), String> {
                let _ = self
                    .0
                    .lock()
                    .unwrap()
                    .send(format!("resize {user} {id} {cols}x{rows}"));
                Ok(())
            }
        }
        let (calls_tx, calls_rx) = std_mpsc::channel();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            terminals: Some(Arc::new(Recorder(Mutex::new(calls_tx)))),
            ..Default::default()
        }));
        let _rx = register_browser(&hub, "alice-client", "alice");
        let (anon_tx, _anon_rx) = mpsc::channel(8);
        hub.register("anon-client", "unknown", anon_tx);
        let wait = std::time::Duration::from_secs(5);
        handle_message(
            &hub,
            "alice-client",
            r#"{"type":"terminal.input","terminalId":"t1","data":"ls\n"}"#,
        )
        .await
        .unwrap();
        assert_eq!(calls_rx.recv_timeout(wait).unwrap(), "write alice t1 ls\n");
        handle_message(
            &hub,
            "alice-client",
            r#"{"type":"terminal.resize","terminalId":"t1","cols":100,"rows":30}"#,
        )
        .await
        .unwrap();
        assert_eq!(
            calls_rx.recv_timeout(wait).unwrap(),
            "resize alice t1 100x30"
        );
        for message in [
            r#"{"type":"terminal.input","terminalId":"t1"}"#,
            r#"{"type":"terminal.resize","terminalId":"t1","cols":0,"rows":30}"#,
            r#"{"type":"terminal.input","data":"x"}"#,
        ] {
            let _ = handle_message(&hub, "alice-client", message).await;
        }
        let _ = handle_message(
            &hub,
            "anon-client",
            r#"{"type":"terminal.input","terminalId":"t1","data":"rm -rf"}"#,
        )
        .await;
        assert!(
            calls_rx
                .recv_timeout(std::time::Duration::from_millis(200))
                .is_err()
        );
    }

    #[tokio::test]
    async fn question_delivery_respects_session_denial_and_revocation() {
        use crate::services::input_requests::{QuestionInput, UserQuestionService};
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Authority(AtomicBool);
        impl WsAuthorizer for Authority {
            fn can_access_session(&self, user: &str, session: &str) -> Result<bool, String> {
                Ok(self.0.load(Ordering::SeqCst) && user == "alice" && session == "allowed")
            }
            fn can_access_resource(&self, _: &str, _: &str) -> Result<bool, String> {
                Ok(false)
            }
        }
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let questions = UserQuestionService::default();
        for session in ["allowed", "denied"] {
            questions.ask(QuestionInput {
                session_id: session.into(),
                user_id: Some("alice".into()),
                ..Default::default()
            });
        }
        let hub = Arc::new(WsHub::new(WsHubConfig {
            questions: Some(questions),
            authorizer: Some(authority.clone()),
            ..Default::default()
        }));
        let mut rx = register_snapshot_client(&hub);
        handle_message(&hub, "client", SUBSCRIBE_PENDING_QUESTIONS)
            .await
            .unwrap();
        let snapshot = rx.try_recv().unwrap();
        let requests = snapshot.value["payload"]["requests"].as_array().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["sessionId"], "allowed");
        assert!(hub.may_deliver("client", &snapshot.scope));
        assert_eq!(
            hub.broadcast_to_user_session("alice", "denied", "user-question.requested", json!({})),
            0
        );
        assert_eq!(
            hub.broadcast_to_user_session("alice", "allowed", "user-question.requested", json!({})),
            1
        );
        let event = rx.try_recv().unwrap();
        assert!(hub.may_deliver("client", &event.scope));
        assert!(hub.bind_session("client", "allowed"));
        assert!(hub.may_deliver("client", &snapshot.scope));
        assert!(hub.may_deliver("client", &event.scope));
        authority.0.store(false, Ordering::SeqCst);
        assert!(!hub.may_deliver("client", &snapshot.scope));
        assert!(!hub.may_deliver("client", &event.scope));
        assert_eq!(
            hub.broadcast_to_user_session("alice", "allowed", "user-question.resolved", json!({})),
            0
        );
        authority.0.store(true, Ordering::SeqCst);
        hub.authenticate_client("client", test_identity("alice"));
        assert!(!hub.may_deliver("client", &snapshot.scope));
        assert!(!hub.may_deliver("client", &event.scope));
    }

    #[tokio::test]
    async fn queued_project_activity_rechecks_membership_before_delivery() {
        use crate::db::worker::DatabaseWorker;
        use crate::ws_user_authority::WsUserAuthority;
        use std::num::NonZeroU16;

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE users (id TEXT PRIMARY KEY);
             CREATE TABLE projects (id TEXT PRIMARY KEY, user_id TEXT, status TEXT);
             CREATE TABLE project_members (project_id TEXT, user_id TEXT);
             INSERT INTO users VALUES ('owner'), ('member');
             INSERT INTO projects VALUES ('project', 'owner', 'active');
             INSERT INTO project_members VALUES ('project', 'member');",
            )
            .unwrap();
        let db = DatabaseWorker::new(connection, NonZeroU16::new(8).unwrap()).unwrap();
        let hub = WsHub::new(WsHubConfig {
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(2),
            ))),
            ..Default::default()
        });
        let mut receiver = register_browser(&hub, "member-client", "member");
        assert_eq!(
            hub.broadcast_project_activity("project", "timestamp", &["member".to_owned()]),
            1
        );
        let queued = receiver.try_recv().unwrap();
        assert!(
            hub.may_deliver_with_session_authority("member-client", &queued.scope)
                .await
        );
        db.run(|db| {
            db.execute(
                "DELETE FROM project_members WHERE project_id='project' AND user_id='member'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !hub.may_deliver_with_session_authority("member-client", &queued.scope)
                .await
        );
    }

    #[tokio::test]
    async fn preview_refresh_requires_a_live_authorized_session_subscriber() {
        use crate::db::worker::DatabaseWorker;
        use crate::services::node_credentials::NodeIdentity;
        use crate::ws_user_authority::WsUserAuthority;
        use std::num::NonZeroU16;

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, user_id TEXT, project_id TEXT,
                    name TEXT, project_path TEXT, created_at TEXT, last_active_at TEXT,
                    viewed_at TEXT, status TEXT, metadata TEXT, shared_with_project INTEGER DEFAULT 0);
                 INSERT INTO sessions VALUES
                    ('chat', 'alice', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0);",
            )
            .unwrap();
        let db = DatabaseWorker::new(connection, NonZeroU16::new(4).unwrap()).unwrap();
        let hub = WsHub::new(WsHubConfig {
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(2),
            ))),
            ..Default::default()
        });
        let connect = |server_id: &str, user_id: &str| {
            let (sender, receiver) = mpsc::channel(8);
            hub.register(server_id, "unknown", sender);
            hub.authenticate_client(server_id, test_identity(user_id));
            receiver
        };
        let mut standby = connect("standby", "alice");
        let mut subscriber = connect("subscriber", "alice");
        let mut foreign = connect("foreign", "bob");
        assert!(!hub.has_session_subscriber("alice", "chat").await);
        assert!(
            !hub.bind_browser_subscription("foreign", Some("chat"), None)
                .await
        );
        assert!(
            hub.bind_browser_subscription("subscriber", Some("chat"), None)
                .await
        );
        assert!(hub.has_session_subscriber("alice", "chat").await);
        assert!(!hub.has_session_subscriber("bob", "chat").await);
        assert!(!hub.has_session_subscriber("alice", "other").await);

        // The refresh gate needs a subscription, while publication reaches the owner's other tab.
        assert_eq!(
            hub.broadcast_to_user_session("alice", "chat", "preview.session", json!({})),
            2
        );
        for (client, receiver) in [("subscriber", &mut subscriber), ("standby", &mut standby)] {
            let message = receiver.try_recv().unwrap();
            assert_eq!(message.value["type"], "preview.session");
            assert!(
                hub.may_deliver_with_session_authority(client, &message.scope)
                    .await
            );
        }
        assert!(foreign.try_recv().is_err());

        {
            let mut inner = hub.inner.lock().unwrap();
            let client = inner.clients.get_mut("subscriber").unwrap();
            client.node = Some((
                "credential".into(),
                NodeIdentity {
                    node_id: "node".into(),
                    user_id: "alice".into(),
                },
            ));
        }
        assert!(!hub.has_session_subscriber("alice", "chat").await);
        {
            let mut inner = hub.inner.lock().unwrap();
            let client = inner.clients.get_mut("subscriber").unwrap();
            client.node = None;
            client.expires_at = 0;
        }
        assert!(!hub.has_session_subscriber("alice", "chat").await);
        hub.inner
            .lock()
            .unwrap()
            .clients
            .get_mut("subscriber")
            .unwrap()
            .expires_at = u64::MAX;

        // Replacing a connection can reuse its ID and generation while the DB lookup is pending.
        let (worker_started, started) = oneshot::channel();
        let (release_worker, release) = std::sync::mpsc::channel();
        let blocked = tokio::spawn({
            let db = db.clone();
            async move {
                db.run(move |_| {
                    let _ = worker_started.send(());
                    release.recv()?;
                    Ok(())
                })
                .await
            }
        });
        started.await.unwrap();
        let mut pending = std::pin::pin!(hub.has_session_subscriber("alice", "chat"));
        assert!(futures_util::poll!(&mut pending).is_pending());
        let replacement = connect("subscriber", "alice");
        assert!(hub.bind_session("subscriber", "chat"));
        release_worker.send(()).unwrap();
        blocked.await.unwrap().unwrap();
        assert!(!pending.await);
        assert!(hub.has_session_subscriber("alice", "chat").await);

        db.run(|db| {
            db.execute("UPDATE sessions SET status='deleted' WHERE id='chat'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(!hub.has_session_subscriber("alice", "chat").await);
        db.run(|db| {
            db.execute("UPDATE sessions SET status='active' WHERE id='chat'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        drop(replacement);
        assert!(!hub.has_session_subscriber("alice", "chat").await);
    }

    const SUBSCRIBE_PENDING_QUESTIONS: &str =
        r#"{"type":"resource.subscribe","payload":{"resource":"root:/pending-questions"}}"#;

    fn snapshot_database() -> crate::db::worker::DatabaseWorker {
        use crate::db::worker::DatabaseWorker;
        use std::num::NonZeroU16;

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, user_id TEXT, project_id TEXT,
                 name TEXT, project_path TEXT, created_at TEXT, last_active_at TEXT, viewed_at TEXT,
                 status TEXT, metadata TEXT, shared_with_project INTEGER DEFAULT 0);
                 INSERT INTO sessions VALUES
                   ('first', 'alice', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0),
                   ('new', 'alice', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0),
                   ('denied', 'bob', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0);",
            )
            .unwrap();
        DatabaseWorker::new(connection, NonZeroU16::new(4).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn filesystem_watch_delivery_rechecks_queued_changes_after_source_restriction() {
        let db = snapshot_database();
        db.run(|db| {
            db.execute_batch(
                "CREATE TABLE project_source_restrictions (
                  user_id TEXT, source_path TEXT, is_directory INTEGER, device INTEGER, inode INTEGER
                );",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let hub = WsHub::new(WsHubConfig {
            session_authority: Some(Arc::new(crate::ws_user_authority::WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(5),
            ))),
            ..Default::default()
        });
        let mut alice = register_browser(&hub, "alice-client", "alice");
        let mut bob = register_browser(&hub, "bob-client", "bob");
        let other_session = register_browser(&hub, "other-session", "alice");
        assert!(hub.bind_session("alice-client", "first"));
        assert!(hub.bind_session("other-session", "new"));
        assert!(hub.bind_session("bob-client", "denied"));

        let payload = json!({"surfaceId":"surface","changes":[{"path":"file","type":"deleted"}]});
        assert_eq!(
            hub.broadcast_filesystem_changes("alice", "first", payload.clone()),
            1
        );
        assert!(other_session.is_empty() && bob.is_empty());
        let queued = alice.try_recv().unwrap();
        assert_eq!(queued.value["type"], "fs.changes");
        assert_eq!(queued.value["sessionId"], "first");
        assert_eq!(queued.value["payload"], payload);
        assert!(
            hub.may_deliver_with_session_authority("alice-client", &queued.scope)
                .await
        );

        db.run(|db| {
            db.execute(
                "INSERT INTO project_source_restrictions VALUES ('alice', '/fixture/file', 0, 1, 2)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !hub.may_deliver_with_session_authority("alice-client", &queued.scope)
                .await
        );

        assert_eq!(
            hub.broadcast_filesystem_changes("bob", "denied", payload),
            1
        );
        let allowed = bob.try_recv().unwrap();
        assert!(
            hub.may_deliver_with_session_authority("bob-client", &allowed.scope)
                .await
        );
        assert!(alice.is_empty() && other_session.is_empty());

        db.run(|db| {
            db.execute("DROP TABLE project_source_restrictions", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !hub.may_deliver_with_session_authority("bob-client", &allowed.scope)
                .await
        );
    }

    fn question_snapshot_fixture() -> (
        Arc<WsHub>,
        crate::db::worker::DatabaseWorker,
        crate::services::input_requests::UserQuestionService,
    ) {
        use crate::services::input_requests::UserQuestionService;
        use crate::ws_user_authority::WsUserAuthority;

        let db = snapshot_database();
        let questions = UserQuestionService::default();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            questions: Some(questions.clone()),
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(5),
            ))),
            ..Default::default()
        }));
        (hub, db, questions)
    }

    async fn block_snapshot_database(
        db: &crate::db::worker::DatabaseWorker,
    ) -> oneshot::Sender<()> {
        let (entered_tx, entered_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let db = db.clone();
        tokio::spawn(async move {
            db.run(move |_| {
                let _ = entered_tx.send(());
                let _ = release_rx.blocking_recv();
                Ok(())
            })
            .await
            .unwrap();
        });
        entered_rx.await.unwrap();
        release_tx
    }

    #[tokio::test]
    async fn question_snapshot_orders_answers_and_new_requests_during_lookup() {
        use crate::services::input_requests::{QuestionInput, SubmitOutcome};

        let (hub, db, questions) = question_snapshot_fixture();
        let ask = |session: &str| {
            questions.ask(QuestionInput {
                session_id: session.into(),
                user_id: Some("alice".into()),
                ..Default::default()
            })
        };
        let answered = ask("first");
        let mut rx = register_snapshot_client(&hub);

        let release = block_snapshot_database(&db).await;
        let subscription = handle_message(&hub, "client", SUBSCRIBE_PENDING_QUESTIONS);
        tokio::pin!(subscription);
        assert!(futures_util::poll!(&mut subscription).is_pending());

        // Registry observers enqueue these events while the ownership query waits.
        let answer = json!({"answers": {"q": {"selected": ["continue"]}}});
        assert_eq!(
            questions.resolve_owned(&answered.id, Some(answer.clone()), "alice"),
            SubmitOutcome::Submitted
        );
        assert_eq!(
            questions.resolve_owned(&answered.id, Some(json!({"late": true})), "alice"),
            SubmitOutcome::Answered
        );
        assert_eq!(answered.result.await.unwrap(), Some(answer));
        assert_eq!(
            hub.broadcast_to_user_session(
                "alice",
                "first",
                "user-question.resolved",
                json!({"id": answered.id, "sessionId": "first", "status": "submitted"}),
            ),
            1
        );
        let same_session = ask("first");
        let new_session = ask("new");
        let denied = ask("denied");
        for (request, session) in [
            (&same_session, "first"),
            (&new_session, "new"),
            (&denied, "denied"),
        ] {
            assert_eq!(
                hub.broadcast_to_user_session(
                    "alice",
                    session,
                    "user-question.requested",
                    json!({"id": request.id, "sessionId": session}),
                ),
                1
            );
        }
        release.send(()).unwrap();
        subscription.await.unwrap();

        let resolved = rx.try_recv().unwrap();
        assert_eq!(resolved.value["type"], "user-question.resolved");
        assert_eq!(resolved.value["payload"]["id"], answered.id);
        assert!(
            hub.may_deliver_with_session_authority("client", &resolved.scope)
                .await
        );
        for (id, allowed) in [
            (&same_session.id, true),
            (&new_session.id, true),
            (&denied.id, false),
        ] {
            let event = rx.try_recv().unwrap();
            assert_eq!(event.value["type"], "user-question.requested");
            assert_eq!(event.value["payload"]["id"].as_str(), Some(id.as_str()));
            assert_eq!(
                hub.may_deliver_with_session_authority("client", &event.scope)
                    .await,
                allowed
            );
        }
        let snapshot = rx.try_recv().unwrap();
        assert_eq!(snapshot.value["type"], "user-question.pending-snapshot");
        assert_eq!(
            snapshot.value["payload"]["requests"],
            json!([
                {"id":same_session.id, "sessionId":"first"},
                {"id":new_session.id, "sessionId":"new"},
            ])
        );
        assert!(
            hub.may_deliver_with_session_authority("client", &snapshot.scope)
                .await
        );
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn question_snapshot_stays_with_original_credentials_and_socket() {
        use crate::services::input_requests::QuestionInput;

        let (hub, db, questions) = question_snapshot_fixture();
        let _pending = questions.ask(QuestionInput {
            session_id: "first".into(),
            user_id: Some("alice".into()),
            ..Default::default()
        });

        for replace_socket in [false, true] {
            let mut original = register_snapshot_client(&hub);
            let release = block_snapshot_database(&db).await;
            let subscription = handle_message(&hub, "client", SUBSCRIBE_PENDING_QUESTIONS);
            tokio::pin!(subscription);
            assert!(futures_util::poll!(&mut subscription).is_pending());

            let replacement = replace_socket.then(|| {
                let (tx, rx) = mpsc::channel(8);
                hub.register("client", "unknown", tx);
                rx
            });
            hub.authenticate_client("client", test_identity("alice"));
            release.send(()).unwrap();
            subscription.await.unwrap();
            assert!(original.try_recv().is_err());
            if let Some(mut replacement) = replacement {
                assert!(replacement.try_recv().is_err());
            }
        }
    }

    const SUBSCRIBE_CHAT_NOTIFICATIONS: &str =
        r#"{"type":"resource.subscribe","payload":{"resource":"root:/chat-notifications"}}"#;

    async fn notification_snapshot_fixture() -> (Arc<WsHub>, crate::db::worker::DatabaseWorker) {
        use crate::services::{
            chat_notifications::ChatNotificationsService, json_state::SessionStateService,
            notification_delivery,
        };
        use crate::ws_user_authority::WsUserAuthority;

        let db = snapshot_database();
        db.run(|db| {
            db.execute_batch(
                "CREATE TABLE session_state(session_id TEXT NOT NULL, key TEXT NOT NULL,
                 value TEXT, updated_at TEXT NOT NULL, PRIMARY KEY(session_id, key));",
            )?;
            let mut notifications =
                ChatNotificationsService::new(Some(SessionStateService::new(db)));
            for session in ["first", "denied"] {
                notifications.set(
                    "alice",
                    &json!({
                        "id": format!("result-{session}"),
                        "sessionId": session,
                        "replaceId": format!("chat-complete:{session}"),
                        "read": false,
                    }),
                )?;
            }
            notification_delivery::publish(db, "alice", "alice-notice", &json!({"title":"Alice"}))?;
            notification_delivery::publish(db, "bob", "bob-notice", &json!({"title":"Bob"}))?;
            Ok(())
        })
        .await
        .unwrap();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(5),
            ))),
            ..Default::default()
        }));

        (hub, db)
    }

    #[tokio::test]
    async fn notification_read_committed_while_handler_is_suspended_still_dismisses_once() {
        let (mut hub, db) = notification_snapshot_fixture().await;
        let (sent, mut phone) = mpsc::unbounded_channel();
        Arc::get_mut(&mut hub)
            .unwrap()
            .config
            .chat_notification_read = Some(Arc::new(move |owner, receipt| {
            sent.send((owner, receipt)).unwrap();
        }));
        let mut recipient = register_snapshot_client(&hub);
        let foreign = register_browser(&hub, "other", "bob");

        for (session, id) in [("first", "result-first"), ("", "alice-notice")] {
            let request =
                json!({"type":"notification.read","sessionId":session,"payload":{"id":id}})
                    .to_string();
            let release = block_snapshot_database(&db).await;
            let mut reader = Box::pin(handle_message(&hub, "client", &request));
            wait_until_snapshot_lookup_is_queued(reader.as_mut(), &db).await;
            release.send(()).unwrap();
            // The writer barrier runs after the receipt job. Never poll its
            // handler again, even to observe a successful write.
            db.run(|_| Ok(())).await.unwrap();
            drop(reader);
            let (owner, state) = tokio::time::timeout(Duration::from_secs(2), phone.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(owner, "alice");
            let replace_id = if session.is_empty() {
                id
            } else {
                "chat-complete:first"
            };
            assert_eq!(
                state,
                json!({"id":id, "sessionId":session,"replaceId":replace_id,"read":true})
            );
            let event = recipient.try_recv().unwrap().value;
            assert_eq!(event["type"], "notification.cleared");
            assert_eq!(event["payload"], state);
            handle_message(&hub, "client", &request).await.unwrap();
            assert!(recipient.is_empty() && foreign.is_empty() && phone.is_empty());
        }
        handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS)
            .await
            .unwrap();
        let latest = recipient.try_recv().unwrap().value;
        assert_eq!(latest["payload"]["notifications"][0]["read"], true);
        assert!(
            latest["payload"]["deliveries"][0]
                .get("notification")
                .is_none()
        );
    }

    #[tokio::test]
    async fn notification_read_cancelled_before_dispatch_or_rejected_never_dismisses() {
        let (mut hub, db) = notification_snapshot_fixture().await;
        let (sent, phone) = mpsc::unbounded_channel();
        Arc::get_mut(&mut hub)
            .unwrap()
            .config
            .chat_notification_read = Some(Arc::new(move |_, receipt| {
            sent.send(receipt).unwrap();
        }));
        let mut recipient = register_snapshot_client(&hub);
        let reads = [
            r#"{"type":"notification.read","sessionId":"first","payload":{"id":"result-first"}}"#,
            r#"{"type":"notification.read","payload":{"id":"alice-notice"}}"#,
        ];
        for read in reads {
            let release = block_snapshot_database(&db).await;
            let mut reader = Box::pin(handle_message(&hub, "client", read));
            wait_until_snapshot_lookup_is_queued(reader.as_mut(), &db).await;
            drop(reader);
            release.send(()).unwrap();
            db.run(|_| Ok(())).await.unwrap();
        }
        for denied in [
            r#"{"type":"notification.read","sessionId":"first","payload":{"id":"stale"}}"#,
            r#"{"type":"notification.read","payload":{"id":"bob-notice"}}"#,
        ] {
            handle_message(&hub, "client", denied).await.unwrap();
        }
        db.run(|db| {
            db.execute_batch(
                "CREATE TRIGGER reject_read BEFORE UPDATE ON session_state
                BEGIN SELECT RAISE(ABORT,'receipt unavailable'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        for read in reads {
            handle_message(&hub, "client", read).await.unwrap();
        }
        handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS)
            .await
            .unwrap();
        let event = recipient.try_recv().unwrap().value;
        assert_eq!(event["type"], "notification.snapshot");
        assert_eq!(event["payload"]["notifications"][0]["read"], false);
        assert_eq!(
            event["payload"]["deliveries"][0]["notification"]["title"],
            "Alice"
        );
        assert!(recipient.is_empty() && phone.is_empty());
    }

    #[tokio::test]
    async fn notification_snapshot_precedes_later_clears_while_subscription_is_suspended() {
        let (hub, db) = notification_snapshot_fixture().await;
        let mut recipient = register_snapshot_client(&hub);
        let _reader = register_browser(&hub, "reader", "alice");

        let release = block_snapshot_database(&db).await;
        let subscription = handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS);
        tokio::pin!(subscription);
        wait_until_snapshot_lookup_is_queued(subscription.as_mut(), &db).await;
        release.send(()).unwrap();

        // Both reads use the same writer after the lookup. Deliberately leave
        // the subscription future unpolled until both clearances are queued.
        for read in [
            r#"{"type":"notification.read","sessionId":"first","payload":{"id":"result-first"}}"#,
            r#"{"type":"notification.read","payload":{"id":"alice-notice"}}"#,
        ] {
            handle_message(&hub, "reader", read).await.unwrap();
        }
        let first = recipient.try_recv().unwrap().value;
        assert_eq!(first["type"], "notification.snapshot");
        assert_eq!(first["payload"]["notifications"][0]["read"], false);
        assert_eq!(
            first["payload"]["deliveries"][0]["notification"]["title"],
            "Alice"
        );
        for id in ["result-first", "alice-notice"] {
            let event = recipient.try_recv().unwrap().value;
            assert_eq!(event["type"], "notification.cleared");
            assert_eq!(event["payload"]["id"], id);
            assert_eq!(event["payload"]["read"], true);
        }
        subscription.await.unwrap();
        assert!(recipient.is_empty());

        handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS)
            .await
            .unwrap();
        let latest = recipient.try_recv().unwrap().value;
        assert_eq!(latest["type"], "notification.snapshot");
        assert_eq!(latest["payload"]["notifications"][0]["read"], true);
        let saved = &latest["payload"]["deliveries"][0];
        assert_eq!(saved["id"], "alice-notice");
        assert!(saved.get("notification").is_none());
    }

    #[tokio::test]
    async fn notification_snapshot_failure_preserves_client_and_full_queue_retires_it() {
        let (hub, db) = notification_snapshot_fixture().await;
        let original = register_snapshot_client(&hub);
        db.run(|db| {
            db.execute_batch("ALTER TABLE session_state RENAME TO unavailable")?;
            Ok(())
        })
        .await
        .unwrap();
        handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS)
            .await
            .unwrap();
        assert!(original.is_empty());
        assert!(hub.has_authority("client"));
        db.run(|db| {
            db.execute_batch("ALTER TABLE unavailable RENAME TO session_state")?;
            Ok(())
        })
        .await
        .unwrap();
        for _ in 0..original.max_capacity() {
            assert!(hub.send_to_client("client", json!({"type":"queued"})));
        }
        handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS)
            .await
            .unwrap();
        assert!(!hub.has_authority("client"));
        assert!(original.is_closed());
    }

    #[tokio::test]
    async fn notification_snapshot_stays_with_original_credentials_and_socket() {
        let (hub, db) = notification_snapshot_fixture().await;
        for replace in [false, true] {
            let original = register_snapshot_client(&hub);
            let generation = SnapshotSocket::current(&hub, "client").unwrap().generation;
            let release = block_snapshot_database(&db).await;
            let subscription = handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS);
            tokio::pin!(subscription);
            wait_until_snapshot_lookup_is_queued(subscription.as_mut(), &db).await;

            let mut active = if replace {
                let replacement = register_snapshot_client(&hub);
                assert_eq!(
                    SnapshotSocket::current(&hub, "client").unwrap().generation,
                    generation,
                );
                replacement
            } else {
                hub.authenticate_client("client", test_identity("alice"));
                original
            };
            release.send(()).unwrap();
            subscription.await.unwrap();
            assert!(active.is_empty());

            handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS)
                .await
                .unwrap();
            let snapshot = active.try_recv().unwrap();
            assert_eq!(snapshot.value["type"], "notification.snapshot");
            let payload = &snapshot.value["payload"];
            assert_eq!(
                payload["notifications"],
                json!([{
                    "id": "result-first",
                    "sessionId": "first",
                    "replaceId": "chat-complete:first",
                    "read": false,
                }])
            );
            assert_eq!(payload["deliveries"].as_array().unwrap().len(), 1);
            assert_eq!(payload["deliveries"][0]["id"], "alice-notice");
            assert!(
                hub.may_deliver_with_session_authority("client", &snapshot.scope)
                    .await
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn notification_snapshot_sends_nothing_when_lookup_expires() {
        let (hub, db) = notification_snapshot_fixture().await;
        let mut original = register_snapshot_client(&hub);
        let release = block_snapshot_database(&db).await;
        let subscription = handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS);
        tokio::pin!(subscription);
        wait_until_snapshot_lookup_is_queued(subscription.as_mut(), &db).await;

        tokio::time::advance(Duration::from_secs(5)).await;
        subscription.await.unwrap();
        release.send(()).unwrap();
        tokio::time::resume();
        // Drain the writer before checking silence, then prove the stored
        // notifications were available and the original socket still works.
        db.run(|_| Ok(())).await.unwrap();
        assert!(original.is_empty());
        assert!(hub.has_authority("client"));
        handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS)
            .await
            .unwrap();
        let snapshot = original.try_recv().unwrap().value;
        assert_eq!(snapshot["payload"]["deliveries"][0]["id"], "alice-notice");
    }

    #[tokio::test]
    async fn notification_snapshot_cancelled_while_queued_leaves_no_late_delivery() {
        let (hub, db) = notification_snapshot_fixture().await;
        let original = register_snapshot_client(&hub);
        let release = block_snapshot_database(&db).await;
        {
            let subscription = handle_message(&hub, "client", SUBSCRIBE_CHAT_NOTIFICATIONS);
            tokio::pin!(subscription);
            wait_until_snapshot_lookup_is_queued(subscription.as_mut(), &db).await;
        }
        release.send(()).unwrap();
        db.run(|_| Ok(())).await.unwrap();
        assert!(original.is_empty());
        assert!(hub.has_authority("client"));
    }

    const SUBSCRIBE_SESSION_WAITS: &str =
        r#"{"type":"resource.subscribe","payload":{"resource":"root:/session-wait"}}"#;

    fn session_wait_snapshot_fixture() -> (
        Arc<WsHub>,
        crate::db::worker::DatabaseWorker,
        crate::runtime::session_waits_host::SessionWaits,
    ) {
        use crate::runtime::session_waits_host::SessionWaits;
        use crate::ws_user_authority::WsUserAuthority;
        use std::sync::{OnceLock, Weak};

        let db = snapshot_database();
        let hub_slot = Arc::new(OnceLock::<Weak<WsHub>>::new());
        let waits = SessionWaits::spawn(
            {
                let hub_slot = hub_slot.clone();
                Arc::new(move |session, payload| {
                    if let Some(hub) = hub_slot.get().and_then(Weak::upgrade) {
                        hub.broadcast_to_session_owners(session, "session-wait.updated", payload);
                    }
                })
            },
            None,
        )
        .unwrap();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            session_waits: Some(waits.clone()),
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(5),
            ))),
            ..Default::default()
        }));
        assert!(hub_slot.set(Arc::downgrade(&hub)).is_ok());
        (hub, db, waits)
    }

    fn register_snapshot_client(hub: &WsHub) -> mpsc::Receiver<OutboundMessage> {
        register_browser(hub, "client", "alice")
    }

    async fn wait_until_snapshot_lookup_is_queued(
        subscription: Pin<&mut impl Future<Output = Result<Disposition, WsError>>>,
        db: &crate::db::worker::DatabaseWorker,
    ) {
        tokio::time::timeout(Duration::from_secs(1), async {
            tokio::select! {
                _ = subscription => panic!("snapshot completed before its ownership lookup"),
                _ = async {
                    while db.queued_jobs() == 0 {
                        tokio::task::yield_now().await;
                    }
                } => {}
            }
        })
        .await
        .expect("snapshot queues its session lookup");
    }

    #[tokio::test]
    async fn session_wait_snapshot_orders_clears_and_new_waits_during_lookup() {
        let (hub, db, waits) = session_wait_snapshot_fixture();
        let mut rx = register_snapshot_client(&hub);
        waits.consent_required("settled", "first", "file.write");
        waits.snapshot().await.unwrap();
        assert_eq!(
            rx.try_recv().unwrap().value["payload"]["waits"][0]["key"],
            "consent:settled"
        );

        let release = block_snapshot_database(&db).await;
        let subscription = handle_message(&hub, "client", SUBSCRIBE_SESSION_WAITS);
        tokio::pin!(subscription);
        wait_until_snapshot_lookup_is_queued(subscription.as_mut(), &db).await;

        waits.consent_resolved("settled");
        waits.consent_required("new", "new", "file.write");
        waits.consent_required("denied", "denied", "terminal.run");
        waits.snapshot().await.unwrap();
        release.send(()).unwrap();
        subscription.await.unwrap();

        let cleared = rx.try_recv().unwrap();
        assert_eq!(cleared.value["type"], "session-wait.updated");
        assert_eq!(
            cleared.value["payload"],
            json!({"sessionId":"first", "waits":[]})
        );
        assert!(
            hub.may_deliver_with_session_authority("client", &cleared.scope)
                .await
        );
        let raised = rx.try_recv().unwrap();
        assert_eq!(raised.value["type"], "session-wait.updated");
        assert_eq!(raised.value["payload"]["waits"][0]["key"], "consent:new");
        assert!(
            hub.may_deliver_with_session_authority("client", &raised.scope)
                .await
        );
        let denied = rx.try_recv().unwrap();
        assert_eq!(denied.value["sessionId"], "denied");
        assert!(
            !hub.may_deliver_with_session_authority("client", &denied.scope)
                .await
        );
        let snapshot = rx.try_recv().unwrap();
        assert_eq!(snapshot.value["type"], "session-wait.snapshot");
        assert_eq!(
            snapshot.value["payload"]["waits"],
            raised.value["payload"]["waits"]
        );
        assert!(
            hub.may_deliver_with_session_authority("client", &snapshot.scope)
                .await
        );
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn session_wait_snapshot_stays_with_original_credentials_and_socket() {
        let (hub, db, waits) = session_wait_snapshot_fixture();
        waits.consent_required("pending", "first", "file.write");
        waits.snapshot().await.unwrap();

        for replace_socket in [false, true] {
            let mut original = register_snapshot_client(&hub);
            let release = block_snapshot_database(&db).await;
            let subscription = handle_message(&hub, "client", SUBSCRIBE_SESSION_WAITS);
            tokio::pin!(subscription);
            wait_until_snapshot_lookup_is_queued(subscription.as_mut(), &db).await;

            let replacement = if replace_socket {
                Some(register_snapshot_client(&hub))
            } else {
                hub.authenticate_client("client", test_identity("alice"));
                None
            };
            release.send(()).unwrap();
            subscription.await.unwrap();
            assert!(original.try_recv().is_err());
            if let Some(mut replacement) = replacement {
                assert!(replacement.try_recv().is_err());
            }
        }
    }

    #[tokio::test]
    async fn session_wait_snapshot_expires_while_registry_is_busy() {
        let (hub, _db, waits) = session_wait_snapshot_fixture();
        let mut rx = register_snapshot_client(&hub);
        let (entered_tx, entered_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let blocked = waits
            .request_snapshot(move |_| {
                let _ = entered_tx.send(());
                let _ = release_rx.blocking_recv();
            })
            .unwrap();
        entered_rx.await.unwrap();

        tokio::time::timeout(
            RECONNECT_SNAPSHOT_TIMEOUT + Duration::from_secs(2),
            handle_message(&hub, "client", SUBSCRIBE_SESSION_WAITS),
        )
        .await
        .expect("snapshot preparation expires")
        .unwrap();
        release_tx.send(()).unwrap();
        blocked.await.unwrap();

        waits.consent_required("after-expiry", "first", "file.write");
        waits.snapshot().await.unwrap();
        let update = rx.try_recv().unwrap();
        assert_eq!(update.value["type"], "session-wait.updated");
        assert_eq!(
            update.value["payload"]["waits"][0]["key"],
            "consent:after-expiry"
        );
        assert!(
            hub.may_deliver_with_session_authority("client", &update.scope)
                .await
        );
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn question_delivery_rechecks_database_ownership() {
        use crate::db::worker::DatabaseWorker;
        use crate::services::input_requests::{QuestionInput, UserQuestionService};
        use crate::ws_user_authority::WsUserAuthority;
        use std::num::NonZeroU16;
        use std::time::Duration;

        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sessions (id TEXT PRIMARY KEY, user_id TEXT, project_id TEXT, name TEXT, project_path TEXT, created_at TEXT, last_active_at TEXT, viewed_at TEXT, status TEXT, metadata TEXT, shared_with_project INTEGER DEFAULT 0); INSERT INTO sessions VALUES ('allowed', 'alice', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0); INSERT INTO sessions VALUES ('denied', 'bob', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0);").unwrap();
        let db = DatabaseWorker::new(db, NonZeroU16::new(4).unwrap()).unwrap();
        let questions = UserQuestionService::default();
        for session in ["allowed", "denied"] {
            questions.ask(QuestionInput {
                session_id: session.into(),
                user_id: Some("alice".into()),
                ..Default::default()
            });
        }
        let hub = Arc::new(WsHub::new(WsHubConfig {
            questions: Some(questions),
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(2),
            ))),
            ..Default::default()
        }));
        let mut rx = register_snapshot_client(&hub);
        handle_message(&hub, "client", SUBSCRIBE_PENDING_QUESTIONS)
            .await
            .unwrap();
        let snapshot = rx.try_recv().unwrap();
        let requests = snapshot.value["payload"]["requests"].as_array().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["sessionId"], "allowed");
        assert!(
            hub.may_deliver_with_session_authority("client", &snapshot.scope)
                .await
        );
        hub.broadcast_to_user_session("alice", "allowed", "user-question.requested", json!({}));
        let event = rx.try_recv().unwrap();
        assert!(
            hub.may_deliver_with_session_authority("client", &event.scope)
                .await
        );
        db.run(|db| {
            db.execute("DELETE FROM sessions WHERE id = ?1", ["allowed"])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !hub.may_deliver_with_session_authority("client", &snapshot.scope)
                .await
        );
        assert!(
            !hub.may_deliver_with_session_authority("client", &event.scope)
                .await
        );
        db.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn session_binding_and_delivery_recheck_after_identity_change() {
        use crate::db::worker::DatabaseWorker;
        use crate::ws_user_authority::WsUserAuthority;
        use std::num::NonZeroU16;
        use std::time::Duration;

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch("CREATE TABLE sessions (id TEXT PRIMARY KEY, user_id TEXT, project_id TEXT, name TEXT, project_path TEXT, created_at TEXT, last_active_at TEXT, viewed_at TEXT, status TEXT, metadata TEXT, shared_with_project INTEGER DEFAULT 0); INSERT INTO sessions VALUES ('s', 'alice', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0);").unwrap();
        let db = DatabaseWorker::new(connection, NonZeroU16::new(4).unwrap()).unwrap();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            session_authority: Some(Arc::new(WsUserAuthority::new(
                db.clone(),
                Duration::from_secs(5),
            ))),
            ..Default::default()
        }));
        let mut rx = register_snapshot_client(&hub);
        assert!(
            hub.bind_browser_subscription("client", Some("s"), None)
                .await
        );
        hub.broadcast_to_session("s", "test", json!({}));
        let event = rx.try_recv().unwrap();
        assert!(
            hub.may_deliver_with_session_authority("client", &event.scope)
                .await
        );
        db.run(|db| {
            db.execute("DELETE FROM sessions WHERE id = 's'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !hub.may_deliver_with_session_authority("client", &event.scope)
                .await
        );
        db.run(|db| { db.execute("INSERT INTO sessions VALUES ('s', 'alice', NULL, 'chat', NULL, 'now', 'now', NULL, 'active', NULL, 0)", [])?; Ok(()) }).await.unwrap();

        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker = db.clone();
        let blocker = tokio::spawn(async move {
            worker
                .run(move |_| {
                    let _ = started_tx.send(());
                    release_rx.recv_timeout(Duration::from_secs(5))?;
                    Ok(())
                })
                .await
        });
        started_rx.await.unwrap();
        let binding = hub.bind_browser_subscription("client", Some("s"), None);
        tokio::pin!(binding);
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(
                binding.as_mut().poll(cx).is_pending()
            ))
            .await
        );
        hub.authenticate_client("client", test_identity("alice"));
        release_tx.send(()).unwrap();
        blocker.await.unwrap().unwrap();
        assert!(!binding.await);
        assert!(
            hub.inner.lock().unwrap().clients["client"]
                .session_id
                .is_none()
        );
        db.shutdown().await.unwrap();
    }

    #[test]
    fn focused_control_interleaves_with_fragmented_message() {
        futures_lite_block(async {
            let mut first = encode_frame_masked(OpCode::Text, b"hel", Some([1, 2, 3, 4]));
            first[0] &= 0x7f;
            first.extend(encode_frame_masked(OpCode::Ping, b"p", Some([1, 2, 3, 4])));
            first.extend(encode_frame_masked(
                OpCode::Continuation,
                b"lo",
                Some([1, 2, 3, 4]),
            ));
            let mut input = first.as_slice();
            let mut state = None;
            let ping = read_frame_inner(&mut input, 1024, true, &mut state)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(ping.opcode, OpCode::Ping);
            let text = read_frame_inner(&mut input, 1024, true, &mut state)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(text.payload, b"hello");
            assert!(state.is_none());
        });
    }

    #[test]
    fn focused_identity_does_not_grant_session_or_resource_access() {
        let hub = WsHub::new(WsHubConfig::default());
        let (tx, _rx) = mpsc::channel(2);
        hub.register("client", "unknown", tx);
        hub.authenticate_client(
            "client",
            WsIdentity {
                user_id: "u".into(),
                session_id: Some("s".into()),
                expires_at: u64::MAX,
            },
        );
        assert_eq!(hub.broadcast_to_session("s", "secret", json!({})), 0);
        assert!(!hub.subscribe("client", "secret"));
    }

    #[test]
    fn focused_preupgraded_socket_uses_connection_loop() {
        futures_lite_block(async {
            let hub = Arc::new(WsHub::new(WsHubConfig::default()));
            let (server, mut client) = tokio::io::duplex(512);
            let task_hub = Arc::clone(&hub);
            let task = tokio::spawn(async move { task_hub.serve_upgraded(server, None).await });
            let frame = tokio::time::timeout(Duration::from_secs(1), read_frame(&mut client, 1024))
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let message: Value = serde_json::from_slice(&frame.payload).unwrap();
            assert_eq!(message["type"], "session.created");
            hub.stop();
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        });
    }

    #[test]
    fn focused_shutdown_interrupts_blocked_handshake_write() {
        futures_lite_block(async {
            let hub = Arc::new(WsHub::new(WsHubConfig::default()));
            let (server, mut client) = tokio::io::duplex(128);
            let task_hub = Arc::clone(&hub);
            let task = tokio::spawn(async move { task_hub.serve_connection(server).await });
            client.write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
            tokio::task::yield_now().await;
            hub.stop();
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("shutdown stalled")
                .unwrap()
                .unwrap();
        });
    }

    #[test]
    fn focused_closed_outbound_terminates_connection() {
        futures_lite_block(async {
            let hub = Arc::new(WsHub::new(WsHubConfig::default()));
            let (server, mut client) = tokio::io::duplex(512);
            let task_hub = Arc::clone(&hub);
            let task = tokio::spawn(async move { task_hub.serve_connection(server).await });
            client.write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
            let mut response = Vec::new();
            while !response.ends_with(b"\r\n\r\n") {
                response.push(client.read_u8().await.unwrap());
            }
            read_frame(&mut client, 1024).await.unwrap().unwrap();
            let id = hub.clients()[0].id.clone();
            // The same sender removal occurs when the outbound queue overflows.
            hub.unregister(&id);
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("closed outbound left socket running")
                .unwrap()
                .unwrap();
        });
    }

    #[test]
    fn focused_blocked_close_frame_is_bounded() {
        futures_lite_block(async {
            let hub = Arc::new(WsHub::new(WsHubConfig::default()));
            let (server, mut client) = tokio::io::duplex(512);
            let task_hub = Arc::clone(&hub);
            let task = tokio::spawn(async move { task_hub.serve_connection(server).await });
            client.write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
            let mut response = Vec::new();
            while !response.ends_with(b"\r\n\r\n") {
                response.push(client.read_u8().await.unwrap());
            }
            read_frame(&mut client, 1024).await.unwrap().unwrap();
            let id = hub.clients()[0].id.clone();
            let payload = json!({"data": "x".repeat(497)});
            assert_eq!(serde_json::to_string(&payload).unwrap().len(), 508);
            assert!(hub.send_to_client(&id, payload));
            tokio::time::timeout(Duration::from_secs(1), async {
                loop {
                    if hub
                        .inner
                        .lock()
                        .unwrap()
                        .clients
                        .get(&id)
                        .unwrap()
                        .outbound
                        .capacity()
                        == hub.config.outbound_capacity
                    {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            client.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
            tokio::time::timeout(Duration::from_secs(3), task)
                .await
                .expect("close frame write stalled")
                .unwrap()
                .unwrap();
        });
    }

    #[test]
    fn focused_overflow_interrupts_blocked_frame_write() {
        futures_lite_block(async {
            let hub = Arc::new(WsHub::new(WsHubConfig {
                outbound_capacity: 1,
                ..Default::default()
            }));
            let (server, mut client) = tokio::io::duplex(512);
            let task_hub = Arc::clone(&hub);
            let task = tokio::spawn(async move { task_hub.serve_connection(server).await });
            client.write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
            let mut response = Vec::new();
            while !response.ends_with(b"\r\n\r\n") {
                response.push(client.read_u8().await.unwrap());
            }
            read_frame(&mut client, 1024).await.unwrap().unwrap();
            let id = hub.clients()[0].id.clone();
            assert!(hub.send_to_client(&id, json!({"data": "x".repeat(8192)})));
            tokio::time::timeout(Duration::from_secs(1), async {
                loop {
                    let ready = hub
                        .inner
                        .lock()
                        .unwrap()
                        .clients
                        .get(&id)
                        .unwrap()
                        .outbound
                        .capacity()
                        == 1;
                    if ready {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("large frame was not dequeued");
            assert!(!task.is_finished());
            assert!(hub.send_to_client(&id, json!({"queued": true})));
            assert!(!hub.send_to_client(&id, json!({"overflow": true})));
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("overflow failed to interrupt write")
                .unwrap()
                .unwrap();
            assert_eq!(hub.client_count(), 0);
        });
    }

    #[test]
    fn focused_shutdown_interrupts_blocked_frame_write() {
        futures_lite_block(async {
            let hub = Arc::new(WsHub::new(WsHubConfig::default()));
            let (server, mut client) = tokio::io::duplex(512);
            let task_hub = Arc::clone(&hub);
            let task = tokio::spawn(async move { task_hub.serve_connection(server).await });
            client.write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await.unwrap();
            let mut response = Vec::new();
            while !response.ends_with(b"\r\n\r\n") {
                response.push(client.read_u8().await.unwrap());
            }
            read_frame(&mut client, 1024).await.unwrap().unwrap();
            let id = hub.clients()[0].id.clone();
            assert!(hub.send_to_client(&id, json!({"data": "x".repeat(8192)})));
            tokio::task::yield_now().await;
            hub.stop();
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("shutdown stalled")
                .unwrap()
                .unwrap();
            assert_eq!(hub.client_count(), 0);
        });
    }

    #[tokio::test]
    async fn focused_current_user_lookup_rechecks_expiry_after_await() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        let (tx, _rx) = mpsc::channel(8);
        let _disconnect = hub.register("expiry-client", "unknown", tx);
        hub.authenticate_client("expiry-client", test_identity("alice"));
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let checking = {
            let hub = hub.clone();
            tokio::spawn(async move {
                hub.current_user_with("expiry-client", |_| async move {
                    let _ = started_tx.send(());
                    release_rx.await.unwrap()
                })
                .await
            })
        };
        started_rx.await.unwrap();
        hub.inner
            .lock()
            .unwrap()
            .clients
            .get_mut("expiry-client")
            .unwrap()
            .expires_at = 0;
        release_tx.send(true).unwrap();
        assert!(!checking.await.unwrap());
    }

    #[tokio::test]
    async fn focused_current_user_lookup_fences_reauthentication() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        let _rx = register_browser(&hub, "c", "alice");
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let checking = {
            let hub = hub.clone();
            tokio::spawn(async move {
                hub.current_user_with("c", |user| async move {
                    assert_eq!(user, "alice");
                    let _ = started_tx.send(());
                    release_rx.await.unwrap()
                })
                .await
            })
        };
        started_rx.await.unwrap();
        hub.authenticate_client("c", test_identity("bob"));
        release_tx.send(true).unwrap();
        assert!(!checking.await.unwrap());
        assert!(
            hub.current_user_with("c", |user| async move { user == "bob" })
                .await
        );
        assert!(!hub.current_user_with("c", |_| async { false }).await);
    }

    /// Suspend one lookup so the test can replace credentials before it finishes.
    struct DeferredUsers {
        blocked: tokio::sync::Notify,
    }

    impl WsUserAuthorityCheck for DeferredUsers {
        fn user_exists<'a>(
            &'a self,
            user: &'a str,
        ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
            Box::pin(async move {
                if user == "blocked" {
                    self.blocked.notify_one();
                    return std::future::pending().await;
                }
                tokio::task::yield_now().await;
                user != "denied"
            })
        }
    }

    fn deferred_login_hub() -> (Arc<WsHub>, Arc<DeferredUsers>) {
        let users = Arc::new(DeferredUsers {
            blocked: tokio::sync::Notify::new(),
        });
        let hub = WsHub::new(WsHubConfig {
            user_authority: Some(users.clone()),
            token_verifier: verifier_with(&[
                ("good", test_identity("alice")),
                ("bad", test_identity("denied")),
                ("wait", test_identity("blocked")),
            ]),
            ..Default::default()
        });
        (Arc::new(hub), users)
    }

    const LOGIN_ALICE: &str = r#"{"type":"authenticate","token":"good"}"#;
    const LOGIN_DENIED: &str = r#"{"type":"authenticate","token":"bad"}"#;

    #[tokio::test]
    async fn stale_checks_cannot_deny_a_replacement_login_or_socket() {
        for message in [
            r#"{"type":"subscribe","sessionId":"old"}"#,
            LOGIN_ALICE,
            LOGIN_DENIED,
        ] {
            for replace in [false, true] {
                let (hub, _) = deferred_login_hub();
                let mut rx = register_browser(&hub, "c", "denied");
                let pending = handle_message(&hub, "c", message);
                tokio::pin!(pending);
                assert!(futures_util::poll!(&mut pending).is_pending());

                if replace {
                    let (tx, replacement) = mpsc::channel(8);
                    hub.register("c", "unknown", tx);
                    assert!(rx.try_recv().is_err());
                    rx = replacement;
                }
                hub.authenticate_client("c", test_identity("bob"));
                assert!(matches!(pending.await.unwrap(), Disposition::Continue));
                assert_eq!(hub.user_connection("c").unwrap().0, "bob");
                assert!(rx.try_recv().is_err());
            }
        }
    }

    #[tokio::test]
    async fn focused_pending_authentication_cannot_replace_new_identity() {
        let (hub, _) = deferred_login_hub();
        let (tx, mut rx) = mpsc::channel(8);
        let _disconnect = hub.register("c", "unknown", tx);
        hub.authenticate_client("c", test_identity("old"));
        let pending = hub.login("c", "good");
        tokio::pin!(pending);
        assert!(futures_util::poll!(&mut pending).is_pending());
        assert!(!hub.has_authority("c"));
        hub.authenticate_client("c", test_identity("bob"));
        assert!(matches!(pending.await, Login::Superseded));
        assert!(
            hub.current_user_with("c", |user| async move { user == "bob" })
                .await
        );
        assert!(matches!(hub.login("c", "bad").await, Login::Denied(_)));
        assert!(!hub.has_authority("c"));
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn focused_pending_authentication_replacement_and_cancellation() {
        let (hub, users) = deferred_login_hub();
        let (tx, _rx) = mpsc::channel(8);
        let _old = hub.register("c", "unknown", tx);
        let pending = hub.login("c", "good");
        tokio::pin!(pending);
        assert!(futures_util::poll!(&mut pending).is_pending());
        let (tx, _rx2) = mpsc::channel(8);
        let _new = hub.register("c", "unknown", tx);
        hub.authenticate_client("c", test_identity("alice"));
        assert!(matches!(pending.await, Login::Superseded));
        assert!(hub.current_user_with("c", |_| async { true }).await);

        let pending = {
            let hub = hub.clone();
            tokio::spawn(async move {
                hub.login("c", "wait").await;
            })
        };
        tokio::time::timeout(Duration::from_secs(2), users.blocked.notified())
            .await
            .unwrap();
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        assert!(!hub.has_authority("c"));
    }

    #[tokio::test]
    async fn focused_current_user_lookup_fences_connection_replacement() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        let (tx, _rx) = mpsc::channel(8);
        let _old_disconnect = hub.register("c", "unknown", tx);
        let identity = test_identity("alice");
        hub.authenticate_client("c", identity.clone());
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let checking = {
            let hub = hub.clone();
            tokio::spawn(async move {
                hub.current_user_with("c", |_| async move {
                    let _ = started_tx.send(());
                    release_rx.await.unwrap()
                })
                .await
            })
        };
        started_rx.await.unwrap();
        let (replacement_tx, _replacement_rx) = mpsc::channel(8);
        let _new_disconnect = hub.register("c", "unknown", replacement_tx);
        hub.authenticate_client("c", identity);
        release_tx.send(true).unwrap();
        assert!(!checking.await.unwrap());
    }

    #[test]
    fn focused_empty_user_identity_is_rejected() {
        let mut verifier = StaticTokenVerifier::default();
        verifier.insert("empty", test_identity(""));
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: Arc::new(verifier),
            ..Default::default()
        }));
        let (tx, mut rx) = mpsc::channel(8);
        hub.register("c", "unknown", tx);
        hub.authenticate_client("c", test_identity(""));
        assert!(!hub.has_authority("c"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let disposition = runtime
            .block_on(handle_message(
                &hub,
                "c",
                r#"{"type":"authenticate","token":"empty"}"#,
            ))
            .unwrap();
        // A token that resolves to an unusable identity is present-but-rejected,
        // so the reference catch sends the UNAUTHORIZED frame and closes 4001.
        let Disposition::Close { code, response, .. } = disposition else {
            panic!("a rejected identity must close the socket");
        };
        assert_eq!(code, CLOSE_UNAUTHORIZED);
        let response = response.expect("a rejected token must carry an error envelope");
        assert_eq!(response["payload"]["code"], "UNAUTHORIZED");
        assert_eq!(response["payload"]["message"], "Authentication failed");
        assert!(rx.try_recv().is_err());
        assert!(!hub.has_authority("c"));
    }

    #[test]
    fn focused_expired_credential_denies_control_and_queued_delivery() {
        struct Allow;
        impl WsAuthorizer for Allow {
            fn can_access_session(&self, _: &str, _: &str) -> Result<bool, String> {
                Ok(true)
            }
            fn can_access_resource(&self, _: &str, _: &str) -> Result<bool, String> {
                Ok(true)
            }
        }
        let hub = WsHub::new(WsHubConfig {
            authorizer: Some(Arc::new(Allow)),
            ..Default::default()
        });
        let mut rx = register_browser(&hub, "c", "alice");
        assert!(hub.bind_session("c", "s"));
        assert_eq!(hub.broadcast_to_session("s", "update", json!({})), 1);
        let queued = rx.try_recv().unwrap();
        hub.inner
            .lock()
            .unwrap()
            .clients
            .get_mut("c")
            .unwrap()
            .expires_at = 0;
        assert!(!hub.has_authority("c"));
        assert!(!hub.may_deliver("c", &queued.scope));
        assert_eq!(hub.broadcast_to_session("s", "update", json!({})), 0);
        assert!(!hub.bind_session("c", "s"));
        hub.authenticate_client("c", test_identity("alice"));
        assert!(hub.has_authority("c"));
        assert!(!hub.may_deliver("c", &queued.scope));
    }

    #[test]
    fn focused_expired_verifier_identity_is_rejected() {
        let verifier = StaticTokenVerifier::new().with_token(
            "expired",
            WsIdentity {
                user_id: "alice".into(),
                session_id: None,
                expires_at: 0,
            },
        );
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: Arc::new(verifier),
            ..Default::default()
        }));
        let (tx, mut rx) = mpsc::channel(8);
        hub.register("c", "unknown", tx);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let disposition = runtime
            .block_on(handle_message(
                &hub,
                "c",
                r#"{"type":"authenticate","token":"expired"}"#,
            ))
            .unwrap();
        // An expired credential is a rejected token, not a silent no-op: the
        // reference catch emits UNAUTHORIZED and closes 4001 without ever
        // emitting `session.created`.
        let Disposition::Close { code, response, .. } = disposition else {
            panic!("an expired credential must close the socket");
        };
        assert_eq!(code, CLOSE_UNAUTHORIZED);
        let response = response.expect("an expired credential must carry an error envelope");
        assert_eq!(response["payload"]["code"], "UNAUTHORIZED");
        assert_eq!(response["payload"]["message"], "Authentication failed");
        assert!(!hub.has_authority("c"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn focused_unauthorized_control_keeps_connection_open() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        let mut rx = register_browser(&hub, "c", "alice");
        assert!(hub.send_to_client("c", json!({"private": true})));
        let old = rx.try_recv().unwrap();
        hub.inner
            .lock()
            .unwrap()
            .clients
            .get_mut("c")
            .unwrap()
            .expires_at = 0;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let disposition = runtime
            .block_on(handle_message(
                &hub,
                "c",
                r#"{"type":"subscribe","sessionId":"s"}"#,
            ))
            .unwrap();
        assert!(matches!(disposition, Disposition::Continue));
        assert!(!hub.may_deliver("c", &old.scope));
        let denial = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &denial.scope));
        assert_eq!(denial.value["payload"]["code"], "UNAUTHORIZED");
        assert_eq!(
            denial.value["payload"]["message"],
            "Authentication or access required"
        );
        let disposition = runtime
            .block_on(handle_message(&hub, "c", r#"{"type":"subscribe"}"#))
            .unwrap();
        assert!(matches!(disposition, Disposition::Continue));
        assert!(hub.may_deliver("c", &denial.scope));
        let second = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &second.scope));
    }

    /// Test double for the shared runtime user authority. Fails closed the same
    /// way the database-backed implementation does and records lookups.
    struct FakeUserDb {
        present: Mutex<HashSet<String>>,
        calls: AtomicU64,
    }

    impl FakeUserDb {
        fn new(users: &[&str]) -> Arc<Self> {
            Arc::new(Self {
                present: Mutex::new(users.iter().map(|user| (*user).to_string()).collect()),
                calls: AtomicU64::new(0),
            })
        }

        fn revoke(&self, user: &str) {
            self.present.lock().unwrap().remove(user);
        }

        fn grant(&self, user: &str) {
            self.present.lock().unwrap().insert(user.to_string());
        }

        fn calls(&self) -> u64 {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl WsUserAuthorityCheck for FakeUserDb {
        fn user_exists<'a>(
            &'a self,
            user_id: &'a str,
        ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.present.lock().unwrap().contains(user_id)
            })
        }
    }

    fn verifier_with(identities: &[(&str, WsIdentity)]) -> Arc<StaticTokenVerifier> {
        let mut verifier = StaticTokenVerifier::default();
        for (token, identity) in identities {
            verifier.insert(*token, identity.clone());
        }
        Arc::new(verifier)
    }

    struct TestSocket {
        client: tokio::io::DuplexStream,
        task: tokio::task::JoinHandle<Result<(), WsError>>,
    }

    impl TestSocket {
        async fn upgrade(hub: &Arc<WsHub>, token: Option<&str>) -> Self {
            let (server, mut client) = tokio::io::duplex(4096);
            let hub = Arc::clone(hub);
            let task = tokio::spawn(async move { hub.serve_connection(server).await });
            let auth = token
                .map(|t| format!("Authorization: Bearer {t}\r\n"))
                .unwrap_or_default();
            let request = format!(
                "GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
                 Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{auth}\r\n"
            );
            tokio::time::timeout(Duration::from_secs(2), async {
                client.write_all(request.as_bytes()).await.unwrap();
                let mut response = Vec::new();
                while !response.ends_with(b"\r\n\r\n") {
                    response.push(client.read_u8().await.unwrap());
                }
                assert!(response.starts_with(b"HTTP/1.1 101 "));
            })
            .await
            .expect("upgrade timed out");
            Self { client, task }
        }

        async fn frame(&mut self) -> Frame {
            tokio::time::timeout(Duration::from_secs(2), read_frame(&mut self.client, 4096))
                .await
                .expect("missing frame")
                .unwrap()
                .unwrap()
        }

        async fn message(&mut self) -> Value {
            let frame = self.frame().await;
            assert_eq!(frame.opcode, OpCode::Text);
            serde_json::from_slice(&frame.payload).unwrap()
        }

        async fn expect_denial(mut self) {
            let payload = self.message().await;
            assert_eq!(payload["type"], "error");
            assert_eq!(payload["payload"]["code"], "UNAUTHORIZED");
            assert_eq!(payload["payload"]["message"], "Authentication failed");
            let close = self.frame().await;
            assert_eq!(close.opcode, OpCode::Close);
            assert_eq!(close.close_code(), Some(CLOSE_UNAUTHORIZED));
            tokio::time::timeout(Duration::from_secs(2), self.task)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        }
    }

    #[tokio::test]
    async fn rejected_upgrade_writes_http_error_without_creating_session() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        let (server, mut client) = tokio::io::duplex(4096);
        client
            .write_all(b"GET /wrong HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), hub.serve_connection(server))
            .await
            .unwrap()
            .unwrap();
        let mut reply = Vec::new();
        client.read_to_end(&mut reply).await.unwrap();
        assert_eq!(
            reply,
            rejection_response(404, "Not Found", "unknown websocket endpoint")
        );
        assert!(hub.clients().is_empty());
    }

    #[tokio::test]
    async fn focused_authority_admits_known_user_at_upgrade() {
        let db = FakeUserDb::new(&["alice"]);
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: verifier_with(&[(
                "good",
                WsIdentity {
                    session_id: Some("s1".into()),
                    ..test_identity("alice")
                },
            )]),
            user_authority: Some(db.clone()),
            ..Default::default()
        }));
        let mut socket = TestSocket::upgrade(&hub, Some("good")).await;
        let payload = socket.message().await;
        assert_eq!(payload["type"], "session.created");
        assert_eq!(payload["payload"]["authenticated"], true);
        // Only an authenticate reply includes the admitted user ID.
        assert_eq!(payload["payload"]["clientId"], hub.clients()[0].id);
        assert!(payload["payload"].get("userId").is_none());
        assert_eq!(db.calls(), 1);
        assert!(hub.has_authority(&hub.clients()[0].id));
        socket.client.shutdown().await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), socket.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn focused_authority_denies_unknown_user_at_upgrade() {
        let db = FakeUserDb::new(&["alice"]);
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: verifier_with(&[("good", test_identity("ghost"))]),
            user_authority: Some(db.clone()),
            ..Default::default()
        }));
        TestSocket::upgrade(&hub, Some("good"))
            .await
            .expect_denial()
            .await;
        assert_eq!(db.calls(), 1);
    }

    #[tokio::test]
    async fn paired_upgrade_cannot_override_a_denied_user() {
        let (mut config, _worker, token) = paired_fixture();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            session_authority: config.session_authority.clone(),
            ..Default::default()
        }));
        let mut socket = TestSocket::upgrade(&hub, Some(&token)).await;
        let created = socket.message().await;
        assert_eq!(created["type"], "session.created");
        assert_eq!(created["payload"]["authenticated"], true);
        assert_eq!(created["payload"]["clientId"], hub.clients()[0].id);
        hub.stop();
        tokio::time::timeout(Duration::from_secs(2), socket.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();

        // The same token is still paired, but now has a denied user identity.
        config.token_verifier = verifier_with(&[(&token, test_identity("ghost"))]);
        config.user_authority = Some(FakeUserDb::new(&["alice"]));
        let denied = Arc::new(WsHub::new(config));
        TestSocket::upgrade(&denied, Some(&token))
            .await
            .expect_denial()
            .await;
    }

    #[test]
    fn focused_authority_revocation_denies_protected_message() {
        let db = FakeUserDb::new(&["alice"]);
        let alice = WsIdentity {
            session_id: Some("s1".into()),
            ..test_identity("alice")
        };
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: verifier_with(&[("good", alice.clone()), ("good2", alice)]),
            user_authority: Some(db.clone()),
            ..Default::default()
        }));
        let (tx, mut rx) = mpsc::channel(8);
        hub.register("c", "unknown", tx);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let disposition = runtime
            .block_on(handle_message(
                &hub,
                "c",
                r#"{"type":"authenticate","token":"good"}"#,
            ))
            .unwrap();
        assert!(matches!(disposition, Disposition::Continue));
        let created = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &created.scope));
        assert!(hub.has_authority("c"));
        assert!(hub.send_to_client("c", json!({ "private": true })));
        let queued = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &queued.scope));

        db.revoke("alice");
        let disposition = runtime
            .block_on(handle_message(
                &hub,
                "c",
                r#"{"type":"subscribe","sessionId":"s1"}"#,
            ))
            .unwrap();
        assert!(matches!(disposition, Disposition::Continue));
        // Queued private traffic from the revoked identity is no longer deliverable.
        assert!(!hub.may_deliver("c", &queued.scope));
        assert!(!hub.has_authority("c"));
        let denial = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &denial.scope));
        assert_eq!(denial.value["payload"]["code"], "UNAUTHORIZED");
        assert_eq!(
            denial.value["payload"]["message"],
            "Authentication or access required"
        );

        // Revocation is not a permanent ban: once the authority knows the user again a
        // fresh credential rebinds the same connection.
        db.grant("alice");
        let disposition = runtime
            .block_on(handle_message(
                &hub,
                "c",
                r#"{"type":"authenticate","token":"good2"}"#,
            ))
            .unwrap();
        assert!(matches!(disposition, Disposition::Continue));
        let rebound = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &rebound.scope));
        assert!(hub.has_authority("c"));
        assert!(db.calls() >= 2);
    }

    #[tokio::test]
    async fn focused_invalid_initial_bearer_sends_error_before_close() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        TestSocket::upgrade(&hub, Some("bad"))
            .await
            .expect_denial()
            .await;
    }

    #[tokio::test]
    async fn focused_empty_user_initial_bearer_sends_error_before_close() {
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: verifier_with(&[("bad", test_identity(""))]),
            ..Default::default()
        }));
        TestSocket::upgrade(&hub, Some("bad"))
            .await
            .expect_denial()
            .await;
    }

    #[tokio::test]
    async fn focused_authentication_failure_sends_error_before_close() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        let mut socket = TestSocket::upgrade(&hub, None).await;
        let created = socket.message().await;
        assert_eq!(created["type"], "session.created");
        assert_eq!(created["payload"]["authenticated"], false);
        assert_eq!(created["payload"]["clientId"], hub.clients()[0].id);
        write_client_frame(
            &mut socket.client,
            OpCode::Text,
            br#"{"type":"authenticate","token":"bad"}"#,
            [1, 2, 3, 4],
        )
        .await
        .unwrap();
        socket.expect_denial().await;
    }

    #[test]
    fn focused_rejected_reauth_clears_identity_and_closes_unauthorized() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        let mut rx = register_browser(&hub, "c", "alice");
        assert!(hub.send_to_client("c", json!({"private": true})));
        let old = rx.try_recv().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let disposition = runtime
            .block_on(handle_message(
                &hub,
                "c",
                r#"{"type":"authenticate","token":"bad"}"#,
            ))
            .unwrap();
        // Reference: a rejected late `authenticate` runs the same catch as the
        // handshake path, which clears the identity, emits the UNAUTHORIZED
        // error frame and then closes with 4001. Anything still queued for the
        // socket is dropped with the connection rather than delivered.
        let Disposition::Close { code, response, .. } = disposition else {
            panic!("a rejected late authenticate must close the socket");
        };
        assert_eq!(code, CLOSE_UNAUTHORIZED);
        let response = response.expect("a rejected late authenticate must carry an error envelope");
        assert_eq!(response["type"], "error");
        assert_eq!(response["payload"]["code"], "UNAUTHORIZED");
        assert_eq!(response["payload"]["message"], "Authentication failed");
        assert!(!hub.has_authority("c"));
        assert!(!hub.may_deliver("c", &old.scope));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn focused_injected_authority_revocation_and_rebinding() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Authority(AtomicBool);
        impl WsAuthorizer for Authority {
            fn can_access_session(&self, user: &str, session: &str) -> Result<bool, String> {
                Ok(self.0.load(Ordering::SeqCst) && user == "alice" && session == "s")
            }
            fn can_access_resource(&self, user: &str, key: &str) -> Result<bool, String> {
                if key == "error" {
                    return Err("offline".into());
                }
                Ok(self.0.load(Ordering::SeqCst) && user == "alice" && key == "root:/nodes")
            }
        }
        let authority = Arc::new(Authority(AtomicBool::new(true)));
        let hub = WsHub::new(WsHubConfig {
            authorizer: Some(authority.clone()),
            ..Default::default()
        });
        let mut rx = register_browser(&hub, "c", "alice");
        assert!(!hub.bind_session("c", "other"));
        assert!(!hub.subscribe("c", "error"));
        assert!(hub.bind_session("c", "s"));
        assert!(hub.subscribe("c", "root:/nodes"));
        assert_eq!(hub.broadcast_to_session("s", "update", json!({})), 1);
        assert_eq!(
            hub.broadcast_to_resource("root:/nodes", "update", json!({})),
            1
        );
        let session = rx.try_recv().unwrap();
        let resource = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &session.scope));
        assert!(hub.may_deliver("c", &resource.scope));
        authority.0.store(false, Ordering::SeqCst);
        assert!(!hub.may_deliver("c", &session.scope));
        assert!(!hub.may_deliver("c", &resource.scope));
        assert_eq!(hub.broadcast_to_session("s", "update", json!({})), 0);
        assert_eq!(
            hub.broadcast_to_resource("root:/nodes", "update", json!({})),
            0
        );
        authority.0.store(true, Ordering::SeqCst);
        hub.authenticate_client("c", test_identity("bob"));
        assert!(!hub.may_deliver("c", &session.scope));
        assert!(!hub.may_deliver("c", &resource.scope));
    }

    #[test]
    fn focused_terminal_authority_revocation_and_reentrant_hub_access() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Authority {
            allowed: AtomicBool,
            hub: Mutex<std::sync::Weak<WsHub>>,
        }
        impl WsAuthorizer for Authority {
            fn can_access_session(&self, _: &str, _: &str) -> Result<bool, String> {
                Ok(false)
            }
            fn can_access_resource(&self, _: &str, _: &str) -> Result<bool, String> {
                Ok(false)
            }
            fn can_access_terminal(&self, user: &str, id: &str) -> Result<bool, String> {
                assert_eq!(
                    self.hub.lock().unwrap().upgrade().unwrap().client_count(),
                    1
                );
                Ok(self.allowed.load(Ordering::SeqCst) && user == "alice" && id == "owned")
            }
        }
        let authority = Arc::new(Authority {
            allowed: AtomicBool::new(true),
            hub: Mutex::new(std::sync::Weak::new()),
        });
        let hub = Arc::new(WsHub::new(WsHubConfig {
            authorizer: Some(authority.clone()),
            ..Default::default()
        }));
        *authority.hub.lock().unwrap() = Arc::downgrade(&hub);
        let mut rx = register_browser(&hub, "c", "alice");
        assert!(!hub.subscribe("c", "owned"));
        for (id, allowed) in [("other", false), ("owned", true)] {
            let ack = envelope(
                "surface.connected",
                None,
                json!({"terminalId":id,"subscribed":true}),
            );
            assert_eq!(
                hub.subscribe_terminal_with_ack("c", id, ack.clone()),
                allowed
            );
            let receipt = rx.try_recv().unwrap();
            assert!(hub.may_deliver("c", &receipt.scope));
            assert_eq!(receipt.value, ack);
        }
        assert_eq!(
            hub.broadcast_to_terminal("owned", "surface.connected", json!({})),
            1
        );
        let queued = rx.try_recv().unwrap();
        assert!(hub.may_deliver("c", &queued.scope));
        authority.allowed.store(false, Ordering::SeqCst);
        assert!(!hub.may_deliver("c", &queued.scope));
        assert_eq!(
            hub.broadcast_to_terminal("owned", "surface.connected", json!({})),
            0
        );
        authority.allowed.store(true, Ordering::SeqCst);
        assert!(hub.unsubscribe_terminal("c", "owned"));
        assert!(!hub.may_deliver("c", &queued.scope));
    }

    #[test]
    fn repair_rejects_unmasked_and_noncanonical_client_frames() {
        let encoded = encode_frame(OpCode::Text, b"hello");
        assert!(matches!(
            futures_lite_block(read_frame_inner(
                &mut encoded.as_slice(),
                1024,
                true,
                &mut None
            )),
            Err(WsError::Protocol(_))
        ));
        let encoded = [0x81, 0xfe, 0, 1];
        assert!(matches!(
            futures_lite_block(read_frame_inner(
                &mut encoded.as_slice(),
                1024,
                true,
                &mut None
            )),
            Err(WsError::Protocol(_))
        ));
    }

    #[test]
    fn repair_rejects_unknown_resource_subscription() {
        futures_lite_block(async {
            let hub = Arc::new(WsHub::new(WsHubConfig::default()));
            let (tx, mut rx) = mpsc::channel(4);
            hub.register("client", "unknown", tx);
            hub.authenticate_client("client", test_identity("user"));
            handle_message(
                &hub,
                "client",
                r#"{"type":"resource.subscribe","payload":{"resource":"secret"}}"#,
            )
            .await
            .unwrap();
            let response = rx.recv().await.unwrap();
            assert_eq!(response.value["type"], "error");
            assert_eq!(
                response.value["payload"]["message"],
                "Unknown resource: secret"
            );
            assert!(response.value["payload"].get("code").is_none());
            assert!(
                hub.inner.lock().unwrap().clients["client"]
                    .subscriptions
                    .is_empty()
            );
        });
    }

    #[test]
    fn sha1_matches_reference_vectors() {
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            sha1_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn frame_round_trip_handles_all_length_classes() {
        for payload in [b"short".to_vec(), vec![b'x'; 126], vec![b'y'; 70_000]] {
            let encoded = encode_frame(OpCode::Text, &payload);
            let decoded = futures_lite_block(read_frame(&mut encoded.as_slice(), 1 << 20)).unwrap();
            let frame = decoded.expect("frame");
            assert_eq!(frame.opcode, OpCode::Text);
            assert_eq!(frame.payload, payload);
            assert!(!frame.masked);
        }
    }

    #[test]
    fn masked_client_frame_is_unmasked_on_read() {
        let encoded = encode_frame_masked(OpCode::Text, b"hello", Some([1, 2, 3, 4]));
        assert_eq!(encoded[1] & 0x80, 0x80);
        let frame = futures_lite_block(read_frame(&mut encoded.as_slice(), 1024))
            .unwrap()
            .expect("frame");
        assert_eq!(frame.payload, b"hello");
        assert!(frame.masked);
    }

    #[test]
    fn oversized_frame_is_rejected() {
        let encoded = encode_frame(OpCode::Binary, &vec![0u8; 4096]);
        let error = futures_lite_block(read_frame(&mut encoded.as_slice(), 1024)).unwrap_err();
        assert!(matches!(error, WsError::TooLarge { .. }));
    }

    /// Run a ready future to completion on a scratch runtime (unit tests only).
    fn futures_lite_block<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(future)
    }

    fn upgrade_request() -> HandshakeRequest {
        HandshakeRequest {
            method: "GET".into(),
            target: "/ws?token=abc".into(),
            headers: vec![
                ("Host".into(), "localhost".into()),
                ("Upgrade".into(), "websocket".into()),
                ("Connection".into(), "Upgrade".into()),
                ("Sec-WebSocket-Version".into(), "13".into()),
                (
                    "Sec-WebSocket-Key".into(),
                    "dGhlIHNhbXBsZSBub25jZQ==".into(),
                ),
            ],
        }
    }

    #[test]
    fn handshake_accepts_valid_upgrade_and_exposes_token() {
        let request = upgrade_request();
        let outcome = negotiate_handshake(&request, "/ws");
        assert_eq!(
            outcome,
            HandshakeOutcome::Accepted {
                accept_key: "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=".into()
            }
        );
        assert_eq!(request.bearer_token().as_deref(), Some("abc"));
    }

    #[test]
    fn focused_initial_token_source_precedence() {
        let mut request = upgrade_request();
        request
            .headers
            .push(("Authorization".into(), "Bearer header".into()));
        request
            .headers
            .push(("Cookie".into(), "other=x; jait_token=cookie".into()));
        request.target = "/ws?token=first&token=second".into();
        assert_eq!(request.bearer_token().as_deref(), Some("first"));
        request.target = "/ws?token=".into();
        assert_eq!(request.bearer_token(), None);
        request.target = "/ws".into();
        assert_eq!(request.bearer_token().as_deref(), Some("header"));
        request.headers.retain(|(key, _)| key != "Authorization");
        assert_eq!(request.bearer_token().as_deref(), Some("cookie"));
    }

    #[test]
    fn handshake_rejects_wrong_path_version_and_key() {
        let mut request = upgrade_request();
        request.target = "/nope".into();
        assert_eq!(negotiate_handshake(&request, "/ws").status(), 404);

        let mut request = upgrade_request();
        for header in request.headers.iter_mut() {
            if header.0.eq_ignore_ascii_case("sec-websocket-version") {
                header.1 = "8".into();
            }
        }
        assert_eq!(negotiate_handshake(&request, "/ws").status(), 426);

        let mut request = upgrade_request();
        for header in request.headers.iter_mut() {
            if header.0.eq_ignore_ascii_case("sec-websocket-key") {
                header.1 = "not-a-key".into();
            }
        }
        assert_eq!(negotiate_handshake(&request, "/ws").status(), 400);
    }

    #[test]
    fn envelope_carries_type_session_timestamp_payload() {
        let value = envelope("subscribed", Some("sess-1"), json!({"k": 1}));
        assert_eq!(value["type"], "subscribed");
        assert_eq!(value["sessionId"], "sess-1");
        assert_eq!(value["payload"]["k"], 1);
        assert!(
            value["timestamp"]
                .as_str()
                .expect("timestamp")
                .ends_with('Z')
        );
    }
}
