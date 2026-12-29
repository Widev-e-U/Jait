use super::{PrimaryLink, console, is_credential};
use serde::Deserialize;
use serde_json::json;
use std::{io, time::Duration};
use tokio::time::{Instant, sleep, timeout_at};
use url::Url;

const REPLY_LIMIT: usize = 8 * 1024;
const MAX_WAIT_SECONDS: i64 = 10 * 60;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartReply {
    request_id: String,
    poll_token: String,
    expires_at: i64,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum Decision {
    Pending,
    Denied,
    Approved {
        credential: String,
        #[serde(rename = "chatToken")]
        chat_token: String,
    },
}

fn unavailable() -> io::Error {
    io::Error::other("Could not reach the gateway for node approval. Check the URL and try again.")
}

fn invalid_reply() -> io::Error {
    io::Error::other("The gateway returned an invalid node approval response.")
}

fn expired() -> io::Error {
    io::Error::other("The node approval expired. Start setup again for a new link.")
}

fn valid_key(value: &str, limit: usize) -> bool {
    !value.is_empty()
        && value.len() <= limit
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn approval_base(endpoint: &Url) -> io::Result<Url> {
    let mut base = endpoint.clone();
    base.set_scheme(if endpoint.scheme() == "wss" {
        "https"
    } else {
        "http"
    })
    .map_err(|_| unavailable())?;
    let prefix = endpoint
        .path()
        .strip_suffix("/ws")
        .ok_or_else(unavailable)?;
    base.set_path(&format!("{prefix}/"));
    Ok(base)
}

async fn read_reply<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
) -> io::Result<T> {
    if !console::has_json_content_type(response.headers()) {
        return Err(invalid_reply());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if chunk.len() > REPLY_LIMIT - body.len() {
            return Err(invalid_reply());
        }
        body.extend_from_slice(&chunk);
    }
    if body.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(invalid_reply());
    }
    serde_json::from_slice(&body).map_err(|_| invalid_reply())
}

pub(super) async fn request(link: &PrimaryLink) -> io::Result<String> {
    let base = approval_base(&link.endpoint)?;
    let pairing = base.join("api/nodes/pairing").map_err(|_| unavailable())?;
    let client = console::gateway_client().map_err(|_| unavailable())?;
    let registration = &link.registration["payload"];
    let result = client
        .post(pairing.clone())
        .json(&json!({
            "id": link.id,
            "name": registration["name"],
            "platform": registration["platform"],
            "capabilities": link.hello["payload"]["capabilities"]["surfaces"],
        }))
        .send()
        .await
        .map_err(|_| unavailable())?;
    if !result.status().is_success() {
        return Err(io::Error::other(format!(
            "The gateway could not start node approval (HTTP {}).",
            result.status().as_u16()
        )));
    }
    let start: StartReply = read_reply(result).await?;
    if !valid_key(&start.request_id, 128)
        || !start
            .poll_token
            .strip_prefix("jait-pair-")
            .is_some_and(|key| valid_key(key, 512))
    {
        return Err(invalid_reply());
    }
    let remaining = start
        .expires_at
        .saturating_sub(chrono::Utc::now().timestamp())
        .min(MAX_WAIT_SECONDS);
    if remaining <= 0 {
        return Err(expired());
    }
    let deadline = Instant::now() + Duration::from_secs(remaining as u64);
    let mut approval = base.join("node-pairing").map_err(|_| unavailable())?;
    approval
        .query_pairs_mut()
        .append_pair("requestId", &start.request_id);
    eprintln!("Open this link to approve this node:\n  {approval}");
    eprintln!("Waiting for approval. Press Ctrl+C to cancel.");

    let mut poll_url = pairing;
    poll_url
        .path_segments_mut()
        .map_err(|_| unavailable())?
        .push(&start.request_id)
        .push("poll");
    timeout_at(deadline, async {
        loop {
            sleep(Duration::from_millis(1200)).await;
            let response = client
                .post(poll_url.clone())
                .bearer_auth(&start.poll_token)
                .send()
                .await
                .map_err(|_| unavailable())?;
            match response.status().as_u16() {
                404 | 410 => return Err(expired()),
                status if !response.status().is_success() => {
                    return Err(io::Error::other(format!(
                        "The gateway could not check node approval (HTTP {status})."
                    )));
                }
                _ => {}
            }
            match read_reply(response).await? {
                Decision::Pending => {}
                Decision::Denied => {
                    return Err(io::Error::other("Node approval was denied in the browser."));
                }
                Decision::Approved {
                    credential,
                    chat_token,
                } if is_credential(&credential)
                    && chat_token
                        .strip_prefix("jait-terminal-chat-")
                        .is_some_and(|key| valid_key(key, 512)) =>
                {
                    return Ok(credential);
                }
                Decision::Approved { .. } => return Err(invalid_reply()),
            }
        }
    })
    .await
    .map_err(|_| expired())?
}
