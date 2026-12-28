//! Only validated chat uploads qualify for the larger JSON transport limit.
//! Never increase the allowance for arbitrary options, prompts or other routes.
use super::{
    ChatBody, ChatRoutes, Request, Response, auth, body, header, parse_chat_request, response,
};
use axum::body::to_bytes;
use serde::{
    Deserialize, Deserializer,
    de::{SeqAccess, Visitor},
};
use serde_json::json;
use std::{fmt, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    attachments: Option<Payload<false>>,
    display_segments: Option<Payload<true>>,
}

struct Payload<const DISPLAY: bool>(usize);
// Count only unescaped, borrowed JSON strings. Do not construct an
// arbitrary 25 MiB Value tree to decide whether it contains a file.
#[derive(Deserialize)]
struct Segment<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<&'a str>,
    #[serde(borrow)]
    data: Option<&'a str>,
}
impl<'de, const DISPLAY: bool> Visitor<'de> for Payload<DISPLAY> {
    type Value = Self;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("bounded upload segments")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        let mut bytes = 0;
        let mut count = 0;
        while let Some(segment) = seq.next_element::<Segment<'_>>()? {
            count += 1;
            if count > 64 {
                return Err(serde::de::Error::custom("Too many segments"));
            }
            if !DISPLAY || matches!(segment.kind, Some("image" | "attachment")) {
                bytes += segment.data.map_or(0, str::len);
            }
        }
        Ok(Self(bytes))
    }
}
impl<'de, const DISPLAY: bool> Deserialize<'de> for Payload<DISPLAY> {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        decoder.deserialize_seq(Self(0))
    }
}

fn has_file_budget(bytes: &[u8], ordinary: usize) -> bool {
    let Ok(input) = serde_json::from_slice::<Envelope>(
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes),
    ) else {
        return false;
    };
    let allowed = input.attachments.map_or(0, |p| p.0) + input.display_segments.map_or(0, |p| p.0);
    allowed > 0 && bytes.len().saturating_sub(allowed) <= ordinary
}

fn too_large() -> Box<Response> {
    Box::new(response(413, json!({"error":"BODY_TOO_LARGE"})))
}

enum Transport {
    Parsed(serde_json::Value),
    Bytes(
        axum::body::Bytes,
        axum::http::HeaderMap,
        usize,
        tokio::sync::OwnedSemaphorePermit,
    ),
}

async fn transport(state: &ChatRoutes, request: Request) -> Result<Transport, Box<Response>> {
    let ordinary = state.limits.body_bytes;
    let Some(slots) = &state.upload_slots else {
        return body(state, request).await.map(Transport::Parsed);
    };
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok());
    if declared.is_some_and(|n| n <= ordinary) {
        return body(state, request).await.map(Transport::Parsed);
    }
    if declared.is_some_and(|n| n > auth::BODY_LIMIT) {
        return Err(too_large());
    }
    let permit = match slots.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) if declared.is_none() => {
            return body(state, request).await.map(Transport::Parsed);
        }
        Err(_) => {
            return Err(Box::new(response(
                503,
                json!({"error":"CHAT_UPLOAD_CAPACITY_UNAVAILABLE"}),
            )));
        }
    };
    let headers = request.headers().clone();
    let bytes = tokio::time::timeout(
        Duration::from_secs(10),
        to_bytes(request.into_body(), auth::BODY_LIMIT),
    )
    .await
    .map_err(|_| Box::new(response(408, json!({"error":"BODY_TIMEOUT"}))))?
    .map_err(|_| too_large())?;
    Ok(Transport::Bytes(bytes, headers, ordinary, permit))
}

pub(super) async fn parse(state: &ChatRoutes, request: Request) -> Result<ChatBody, Box<Response>> {
    match transport(state, request).await? {
        Transport::Parsed(value) => parse_chat_request(value),
        Transport::Bytes(bytes, headers, ordinary, permit) => {
            // Keep CPU-heavy parsing and validation of large base64 strings off
            // the async runtime. Cancellation cannot free a slot while it is in use.
            tokio::task::spawn_blocking(move || {
                let _slot = permit;
                if bytes.len() > ordinary && !has_file_budget(&bytes, ordinary) {
                    return Err(too_large());
                }
                let value = auth::parse_body_bytes(None, &bytes, &headers)?;
                parse_chat_request(value)
            })
            .await
            .map_err(|_| Box::new(auth::internal_error()))?
        }
    }
}

/// Same transport budget as an upload-bearing send, for routes whose validated
/// shape is not `ChatBody` (steering carries the same inline attachments).
pub(super) async fn parse_value(
    state: &ChatRoutes,
    request: Request,
) -> Result<serde_json::Value, Box<Response>> {
    match transport(state, request).await? {
        Transport::Parsed(value) => Ok(value),
        Transport::Bytes(bytes, headers, ordinary, permit) => {
            tokio::task::spawn_blocking(move || {
                let _slot = permit;
                if bytes.len() > ordinary && !has_file_budget(&bytes, ordinary) {
                    return Err(too_large());
                }
                auth::parse_body_bytes(None, &bytes, &headers)
            })
            .await
            .map_err(|_| Box::new(auth::internal_error()))?
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_actual_file_fields_extend_the_transport_budget() {
        let data = "YQ==".repeat(1024);
        for payload in [
            json!({"attachments":[{"data":data}]}),
            json!({"displaySegments":[{"type":"image","data":data}]}),
            json!({"displaySegments":[{"type":"attachment","data":data}],"attachments":[{"data":data}]}),
        ] {
            assert!(has_file_budget(payload.to_string().as_bytes(), 256));
        }
        for payload in [
            json!({"data":data}),
            json!({"content":data}),
            json!({"displaySegments":[{"type":"text","data":data}]}),
            json!({"displaySegments":[{"type":"image","data":data}],"other":data}),
            json!({"attachments":vec![json!({"data":"a"});65]}),
        ] {
            assert!(!has_file_budget(payload.to_string().as_bytes(), 256));
        }
    }
}
