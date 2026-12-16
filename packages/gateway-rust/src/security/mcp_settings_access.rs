//! Node-compatible proof for a supervised CLI's deferred settings tools.
//! This is an additional binding on a short-lived authenticated turn. A
//! standalone signature is never an authentication token.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, crypto};
use subtle::ConstantTimeEq;

pub(crate) const HEADER: &str = "x-jait-settings-access";
pub(crate) const MODE: &str = "supervised";

fn mac(secret: &str, owner: &str, session: &str, root: &str, mode: &str) -> Option<[u8; 32]> {
    if [secret, owner, session, root].iter().any(|v| v.is_empty())
        || !matches!(mode, MODE | "full-access")
    {
        return None;
    }
    let payload = serde_json::to_vec(&["mcp-settings-v1", owner, session, root, mode]).ok()?;
    // Use the gateway's existing RustCrypto HMAC provider. JWT signatures
    // are base64url, whereas the Node MCP header uses lower-case hex.
    let encoded = crypto::sign(
        &payload,
        &EncodingKey::from_secret(secret.as_bytes()).ok()?,
        Algorithm::HS256,
    )
    .ok()?;
    URL_SAFE_NO_PAD.decode(encoded).ok()?.try_into().ok()
}

pub(crate) fn sign(secret: &str, owner: &str, session: &str, root: &str) -> Option<String> {
    mac(secret, owner, session, root, MODE).map(hex::encode)
}

pub(crate) fn verify(
    headers: &axum::http::HeaderMap,
    secret: &str,
    owner: &str,
    session: &str,
    root: &str,
) -> bool {
    let mut values = headers.get_all(HEADER).iter();
    let Some(value) = values.next().map(|v| v.as_bytes()) else {
        return false;
    };
    if values.next().is_some()
        || value.len() != 64
        || !value.iter().all(|v| matches!(v,b'0'..=b'9'|b'a'..=b'f'))
    {
        return false;
    }
    let mut actual = [0; 32];
    if hex::decode_to_slice(value, &mut actual).is_err() {
        return false;
    }
    mac(secret, owner, session, root, MODE)
        .is_some_and(|expected| bool::from(expected.ct_eq(&actual)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    #[test]
    fn settings_access_requires_the_unique_exact_node_proof_for_this_supervised_session() {
        let key = "fixture-key-for-scoped-settings-only";
        let owner = "owner-α";
        let root = "/project/文 \"docs\"";
        let session = "chat-1";
        // createHmac("sha256", key).update(JSON.stringify([...])).digest("hex")
        let fixture = "4ed8e2e9d60ad6dd4c1fd3f753eeed8fc0de32516daf5d60a91618a36a9692b1";
        assert_eq!(sign(key, owner, session, root).as_deref(), Some(fixture));
        let mut headers = HeaderMap::new();
        assert!(!verify(&headers, key, owner, session, root));
        headers.insert(HEADER, fixture.parse().unwrap());
        assert!(verify(&headers, key, owner, session, root));
        assert!(!verify(&headers, key, "other", session, root));
        assert!(!verify(&headers, key, owner, "chat-2", root));
        assert!(!verify(&headers, key, owner, session, "/project"));
        assert!(!verify(&headers, "other", owner, session, root));
        headers.append(HEADER, fixture.parse().unwrap());
        assert!(!verify(&headers, key, owner, session, root));
        for value in [
            fixture.to_uppercase(),
            fixture[1..].into(),
            "z".repeat(64),
            hex::encode(mac(key, owner, session, root, "full-access").unwrap()),
        ] {
            headers.insert(HEADER, value.parse().unwrap());
            assert!(!verify(&headers, key, owner, session, root));
        }
    }
}
