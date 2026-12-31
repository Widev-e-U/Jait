//! Node-compatible proof for a CLI turn's deferred settings tools.
//! This is an additional binding on a short-lived authenticated turn. A
//! standalone signature is never an authentication token.
use crate::providers::contracts::RuntimeMode;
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

pub(crate) fn sign(
    secret: &str,
    owner: &str,
    session: &str,
    root: &str,
    mode: RuntimeMode,
) -> Option<String> {
    mac(secret, owner, session, root, mode.as_str()).map(hex::encode)
}

pub(crate) fn verify(
    headers: &axum::http::HeaderMap,
    secret: &str,
    owner: &str,
    session: &str,
    root: &str,
    mode: RuntimeMode,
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
    mac(secret, owner, session, root, mode.as_str())
        .is_some_and(|expected| bool::from(expected.ct_eq(&actual)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn both_trusted_turn_modes_match_the_typescript_settings_contract() {
        let reference = std::process::Command::new("bun").current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["-e", r#"
                import {signMcpSettingsAccess,verifyMcpSettingsAccess} from '../gateway/src/security/mcp-settings-access.ts';
                const fixture=['settings-interoperability-fixture','owner-α','session-1','/workspace/文'];
                const modes=['supervised','full-access'];
                console.log(JSON.stringify(modes.map(mode=>{
                    const signature=signMcpSettingsAccess(...fixture,mode);
                    return [signature,modes.map(candidate=>verifyMcpSettingsAccess(signature,...fixture,candidate))];
                })));
            "#]).output().unwrap();
        assert!(
            reference.status.success(),
            "{}",
            String::from_utf8_lossy(&reference.stderr)
        );
        let expected: serde_json::Value = serde_json::from_slice(&reference.stdout).unwrap();
        let key = "settings-interoperability-fixture";
        let owner = "owner-α";
        let session = "session-1";
        let root = "/workspace/文";
        let modes = [RuntimeMode::Supervised, RuntimeMode::FullAccess];
        for (i, mode) in modes.into_iter().enumerate() {
            let signature = sign(key, owner, session, root, mode).unwrap();
            assert_eq!(signature, expected[i][0]);
            let mut headers = HeaderMap::new();
            headers.insert(HEADER, signature.parse().unwrap());
            for (j, candidate) in modes.into_iter().enumerate() {
                let allowed = verify(&headers, key, owner, session, root, candidate);
                assert_eq!(allowed, i == j);
                assert_eq!(allowed, expected[i][1][j]);
            }
        }
    }

    #[test]
    fn settings_access_requires_the_unique_exact_node_proof_for_this_supervised_session() {
        let key = "fixture-key-for-scoped-settings-only";
        let owner = "owner-α";
        let root = "/project/文 \"docs\"";
        let session = "chat-1";
        // createHmac("sha256", key).update(JSON.stringify([...])).digest("hex")
        let fixture = "4ed8e2e9d60ad6dd4c1fd3f753eeed8fc0de32516daf5d60a91618a36a9692b1";
        assert_eq!(
            sign(key, owner, session, root, RuntimeMode::Supervised).as_deref(),
            Some(fixture)
        );
        let mut headers = HeaderMap::new();
        assert!(!verify(
            &headers,
            key,
            owner,
            session,
            root,
            RuntimeMode::Supervised
        ));
        headers.insert(HEADER, fixture.parse().unwrap());
        assert!(verify(
            &headers,
            key,
            owner,
            session,
            root,
            RuntimeMode::Supervised
        ));
        assert!(!verify(
            &headers,
            key,
            "other",
            session,
            root,
            RuntimeMode::Supervised
        ));
        assert!(!verify(
            &headers,
            key,
            owner,
            "chat-2",
            root,
            RuntimeMode::Supervised
        ));
        assert!(!verify(
            &headers,
            key,
            owner,
            session,
            "/project",
            RuntimeMode::Supervised
        ));
        assert!(!verify(
            &headers,
            "other",
            owner,
            session,
            root,
            RuntimeMode::Supervised
        ));
        headers.append(HEADER, fixture.parse().unwrap());
        assert!(!verify(
            &headers,
            key,
            owner,
            session,
            root,
            RuntimeMode::Supervised
        ));
        for value in [
            fixture.to_uppercase(),
            fixture[1..].into(),
            "z".repeat(64),
            hex::encode(mac(key, owner, session, root, "full-access").unwrap()),
        ] {
            headers.insert(HEADER, value.parse().unwrap());
            assert!(!verify(
                &headers,
                key,
                owner,
                session,
                root,
                RuntimeMode::Supervised
            ));
        }
    }
}
