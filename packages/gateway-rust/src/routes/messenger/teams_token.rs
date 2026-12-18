//! Staged port of the TypeScript Teams browser token lift
//! (`packages/gateway/src/services/bridge-reauth.ts`): `pickRefreshToken`
//! and `matchesTenant`, plus the passkey chooser classification.
//!
//! WIRED BUT NOT YET CALLED: declared in `routes/messenger.rs` and
//! unit-tested, but no production caller exists until a CDP
//! evaluate/network-log channel is added to the login browser.
//!
//! Security note: the TypeScript flow reads token *response bodies*
//! from the browser's own network log. The shipped Rust coverage row
//! records the opposite posture ("No sign-in tokens are obtained from
//! browser storage or captured traffic"). Keeping this port staged
//! preserves that posture until the CDP channel and its consent scope
//! are decided explicitly; the pure logic is ported faithfully so the
//! decision only concerns the data source, not the selection rules.

#![allow(dead_code)]

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;

const TOKEN_ENDPOINT: &str = "/oauth2/v2.0/token";
/// Teams web client id (`TEAMS_CLIENT_ID` in bridge-reauth.ts).
const TEAMS_CLIENT_ID: &str = "5e3ce6c0-2b1f-4285-8d4b-75ee78787346";
const MIN_REFRESH_TOKEN_LEN: usize = 100;

/// The slice of one browser network-log entry the picker reads
/// (`NetworkEntryLike` in bridge-reauth.ts), flattened at the seam
/// where a future CDP `networkLog` source will feed it.
#[derive(Clone, Debug, Default)]
pub(super) struct NetworkEntryLike {
    pub(super) url: Option<String>,
    pub(super) status: Option<i64>,
    pub(super) request_body_text: Option<String>,
    pub(super) response_body_text: Option<String>,
}

/// Newest successful token response issued to the Teams web client that
/// carries a refresh token. Mirrors `pickRefreshToken` exactly,
/// including the tenant-less substring client check.
pub(super) fn pick_refresh_token(
    entries: &[NetworkEntryLike],
    tenant_id: Option<&str>,
) -> Option<String> {
    for entry in entries.iter().rev() {
        if entry.status != Some(200) {
            continue;
        }
        let Some(url) = entry.url.as_deref() else {
            continue;
        };
        if !url.contains(TOKEN_ENDPOINT) {
            continue;
        }
        let request = entry.request_body_text.as_deref().unwrap_or("");
        match tenant_id {
            Some(_) => {
                let client_id = url::form_urlencoded::parse(request.as_bytes())
                    .find(|(key, _)| &**key == "client_id")
                    .map(|(_, value)| value.into_owned());
                if client_id.as_deref() != Some(TEAMS_CLIENT_ID) {
                    continue;
                }
            }
            None => {
                if !request.is_empty() && !request.contains(TEAMS_CLIENT_ID) {
                    continue;
                }
            }
        }
        let Ok(body) =
            serde_json::from_str::<Value>(entry.response_body_text.as_deref().unwrap_or(""))
        else {
            continue;
        };
        if let Some(tenant) = tenant_id
            && !matches_tenant(url, body.get("id_token"), tenant)
        {
            continue;
        }
        if let Some(token) = body.get("refresh_token").and_then(Value::as_str)
            && token.len() >= MIN_REFRESH_TOKEN_LEN
        {
            return Some(token.to_owned());
        }
    }
    None
}

/// Tenant evidence comes from the token response, not the browser's
/// displayed URL. The ID token is used only to correlate an HTTPS
/// response from Microsoft; it is not accepted as a signed identity
/// assertion. Mirrors `matchesTenant` in bridge-reauth.ts.
pub(super) fn matches_tenant(raw_url: &str, id_token: Option<&Value>, tenant_id: &str) -> bool {
    let Ok(url) = url::Url::parse(raw_url) else {
        return false;
    };
    if url.scheme() != "https"
        || url.host_str() != Some("login.microsoftonline.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let path = url.path();
    let Some(authority) = path
        .strip_prefix('/')
        .and_then(|rest| rest.split('/').next())
        .filter(|authority| !authority.is_empty())
    else {
        return false;
    };
    let remainder = &path[1 + authority.len()..];
    if remainder != "/oauth2/v2.0/token" && remainder != "/oauth2/v2.0/token/" {
        return false;
    }
    let authority = authority.to_ascii_lowercase();
    let expected = tenant_id.to_ascii_lowercase();
    if authority != expected && !matches!(authority.as_str(), "common" | "organizations") {
        return false;
    }
    match id_token.and_then(Value::as_str) {
        Some(token) => {
            let mut parts = token.split('.');
            let (Some(_header), Some(payload), Some(_signature)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return false;
            };
            if parts.next().is_some() || payload.is_empty() {
                return false;
            }
            let Ok(decoded) = URL_SAFE_NO_PAD.decode(payload) else {
                return false;
            };
            let Ok(claims) = serde_json::from_slice::<Value>(&decoded) else {
                return false;
            };
            claims
                .get("tid")
                .and_then(Value::as_str)
                .is_some_and(|tid| tid.eq_ignore_ascii_case(&expected))
        }
        None => authority == expected,
    }
}

/// Origins whose pages may be asked to open Microsoft's passkey
/// chooser (`openPasskey` in bridge-reauth.ts). Teams itself is never
/// scripted; only Microsoft's own sign-in origins are.
pub(super) fn passkey_origin_allowed(origin: &str) -> bool {
    matches!(
        origin,
        "https://login.microsoftonline.com"
            | "https://login.live.com"
            | "https://login.microsoft.com"
    )
}

/// Origins where the sign-in email prefill may run (`prefillEmail`).
pub(super) fn prefill_origin_allowed(origin: &str) -> bool {
    matches!(
        origin,
        "https://login.microsoftonline.com" | "https://login.live.com"
    )
}

/// The exact in-page script `openPasskey` evaluates in the Microsoft
/// page. Staged for the future CDP evaluate channel; today no Rust
/// code evaluates it anywhere.
pub(super) const PASSKEY_EVALUATE_SCRIPT: &str = r#"(() => {
  if (!['https://login.microsoftonline.com', 'https://login.live.com', 'https://login.microsoft.com'].includes(location.origin)) return 'unavailable';
  const visible = (selector, labels) => Array.from(document.querySelectorAll(selector)).find(el =>
    el.getClientRects().length && !el.disabled && el.getAttribute('aria-disabled') !== 'true' &&
    (!labels || labels.includes((el.getAttribute('aria-label') || el.innerText || '').trim().toLowerCase())));
  const controls = 'button, a, [role="button"]';
  const passkey = visible('#idA_PasskeySignIn, #idA_WebAuthn, [data-test-id="fidoTile"], [data-value="FidoKey"]')
    || visible(controls, ['face, fingerprint, pin or security key', 'sign in with a passkey', 'use a passkey']);
  if (passkey) { passkey.click(); return 'opened'; }
  const options = visible('#idA_PWD_SwitchToCredPicker, #idA_SignInOptions, #signInOptions')
    || visible(controls, ['sign-in options', 'other ways to sign in']);
  if (!options) return 'unavailable';
  options.click();
  return 'options';
})()"#;

/// Map the in-page script result to the wire status, mirroring the
/// tail of `openPasskey`: only `opened`/`options` pass through,
/// everything else (including evaluation failure) is `unavailable`.
pub(super) fn classify_passkey_result(value: Option<&str>) -> &'static str {
    match value {
        Some("opened") => "opened",
        Some("options") => "options",
        _ => "unavailable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";
    const GUEST: &str = "11111111-1111-1111-1111-111111111111";
    const HOME: &str = "22222222-2222-2222-2222-222222222222";

    fn token() -> String {
        "r".repeat(120)
    }

    fn entry() -> NetworkEntryLike {
        NetworkEntryLike {
            url: Some(URL.into()),
            status: Some(200),
            request_body_text: Some(format!(
                "client_id={TEAMS_CLIENT_ID}&grant_type=authorization_code"
            )),
            response_body_text: Some(format!("{{\"refresh_token\":\"{}\"}}", token())),
        }
    }

    fn id_token(tid: &str) -> String {
        let payload = URL_SAFE_NO_PAD.encode(format!("{{\"tid\":\"{tid}\"}}"));
        format!("header.{payload}.signature")
    }

    fn response_with_tid(tid: &str) -> String {
        format!(
            "{{\"refresh_token\":\"{}\",\"id_token\":\"{}\"}}",
            token(),
            id_token(tid)
        )
    }

    #[test]
    fn returns_the_refresh_token_of_the_teams_web_client() {
        assert_eq!(
            pick_refresh_token(&[entry()], None).as_deref(),
            Some(token().as_str())
        );
    }

    #[test]
    fn waits_for_the_selected_tenant_instead_of_the_home_tenant() {
        let mut home_only = entry();
        home_only.response_body_text = Some(response_with_tid(HOME));
        assert_eq!(pick_refresh_token(&[home_only.clone()], Some(GUEST)), None);

        let mut guest = entry();
        guest.response_body_text = Some(response_with_tid(GUEST));
        assert_eq!(
            pick_refresh_token(&[home_only, guest.clone()], Some(GUEST)).as_deref(),
            Some(token().as_str())
        );

        let mut guest_url = entry();
        guest_url.url = Some(format!(
            "https://login.microsoftonline.com/{GUEST}/oauth2/v2.0/token"
        ));
        assert_eq!(
            pick_refresh_token(&[guest_url.clone()], Some(GUEST)).as_deref(),
            Some(token().as_str())
        );

        guest_url.response_body_text = Some(response_with_tid(HOME));
        assert_eq!(pick_refresh_token(&[guest_url], Some(GUEST)), None);

        assert_eq!(pick_refresh_token(&[entry()], Some(GUEST)), None);

        let mut no_request = guest.clone();
        no_request.request_body_text = None;
        assert_eq!(pick_refresh_token(&[no_request], Some(GUEST)), None);

        let mut foreign_host = guest.clone();
        foreign_host.url = Some(format!("https://example.com/{GUEST}/oauth2/v2.0/token"));
        assert_eq!(pick_refresh_token(&[foreign_host], Some(GUEST)), None);

        let mut bad_id_token = entry();
        bad_id_token.response_body_text = Some(format!(
            "{{\"refresh_token\":\"{}\",\"id_token\":\"bad\"}}",
            token()
        ));
        assert_eq!(pick_refresh_token(&[bad_id_token], Some(GUEST)), None);
    }

    #[test]
    fn ignores_other_clients_failures_and_short_tokens() {
        let mut other_client = entry();
        other_client.request_body_text = Some("client_id=other".into());
        assert_eq!(pick_refresh_token(&[other_client], None), None);

        let mut failed = entry();
        failed.status = Some(400);
        assert_eq!(pick_refresh_token(&[failed], None), None);

        let mut short = entry();
        short.response_body_text = Some("{\"refresh_token\":\"short\"}".into());
        assert_eq!(pick_refresh_token(&[short], None), None);

        let mut truncated = entry();
        truncated.response_body_text = Some("{\"refresh".into());
        assert_eq!(pick_refresh_token(&[truncated], None), None);
    }

    #[test]
    fn passkey_classification_and_origin_guards_match_typescript() {
        assert_eq!(classify_passkey_result(Some("opened")), "opened");
        assert_eq!(classify_passkey_result(Some("options")), "options");
        assert_eq!(classify_passkey_result(Some("unavailable")), "unavailable");
        assert_eq!(classify_passkey_result(None), "unavailable");
        assert!(passkey_origin_allowed("https://login.microsoftonline.com"));
        assert!(passkey_origin_allowed("https://login.microsoft.com"));
        assert!(!passkey_origin_allowed("https://teams.microsoft.com"));
        assert!(prefill_origin_allowed("https://login.live.com"));
        assert!(!prefill_origin_allowed("https://login.microsoft.com"));
    }
}
