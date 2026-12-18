use super::*;
use crate::{db, security::http_auth::current_timestamp};
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request},
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

const ISSUER: &str = "https://identity.example.test/tenant";
const ORIGIN: &str = "https://jait.example.test";
const PASSWORD: &str = "isolated-test-password";
const START: &str = "/api/auth/oidc/start";
const LINK: &str = "/api/auth/oidc/link";
const SECRET: &str = "isolated-test-signing-secret";

#[derive(Default)]
struct FixtureState {
    nonce: String,
    challenge: String,
    wrong_nonce: bool,
    wrong_key: bool,
    exchanges: usize,
    token_fields: serde_json::Map<String, Value>,
    token_endpoint: Option<&'static str>,
    groups: Option<Value>,
    basic_only: bool,
    auto_provision: bool,
}

fn fixture(state: Arc<Mutex<FixtureState>>, allowed_group: Option<&str>) -> Provider {
    let key = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
    let wrong_key = Ed25519KeyPair::from_seed_unchecked(&[43; 32]).unwrap();
    Provider::new(OidcSettings {
        issuer: ISSUER.into(),
        client_id: "client".into(),
        client_secret: "secret with +".into(),
        label: None,
        endpoint_hosts: vec!["tokens.example.test".into()],
        allowed_group: allowed_group.map(str::to_owned),
        auto_provision: allowed_group.is_some(),
    }).with_fixture(move |url, body, authorization| {
        let mut state = state.lock().unwrap();
        Ok(match url.as_str() {
            "https://identity.example.test/tenant/.well-known/openid-configuration" => {
                assert!(body.is_none());
                json!({
                    "issuer": ISSUER,
                    "authorization_endpoint": "https://identity.example.test/authorize?provider=fixture",
                    "token_endpoint": state.token_endpoint.unwrap_or("https://tokens.example.test/token"),
                    "jwks_uri": "https://tokens.example.test/jwks",
                    "id_token_signing_alg_values_supported": ["EdDSA"],
                    "authorization_response_iss_parameter_supported": true,
                    "token_endpoint_auth_methods_supported": if state.basic_only { vec!["client_secret_basic"] } else { vec!["client_secret_post"] },
                })
            }
            "https://tokens.example.test/token" => {
                let form: HashMap<_, _> = url::form_urlencoded::parse(body.as_ref().unwrap().as_bytes()).collect();
                let field = |name| form.get(name).unwrap().as_ref();
                assert_eq!(field("code"), "provider code+");
                assert_eq!(field("grant_type"), "authorization_code");
                if state.basic_only {
                    let expected = base64::engine::general_purpose::STANDARD.encode("client:secret+with+%2B");
                    assert_eq!(authorization, Some(format!("Basic {expected}")));
                    assert!(!form.contains_key("client_id"));
                    assert!(!form.contains_key("client_secret"));
                } else {
                    assert!(authorization.is_none());
                    assert_eq!(field("client_id"), "client");
                    assert_eq!(field("client_secret"), "secret with +");
                }
                assert_eq!(field("redirect_uri"), format!("{ORIGIN}{CALLBACK_PATH}"));
                assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(field("code_verifier"))), state.challenge);
                state.exchanges += 1;
                let now = current_timestamp();
                let nonce = if state.wrong_nonce { "unexpected" } else { &state.nonce };
                let payload = json!({
                    "iss": ISSUER, "sub": "subject", "aud": "client", "nonce": nonce,
                    "iat": now, "exp": now + 60,
                    "groups": state.groups, "preferred_username": "owner",
                });
                let header = json!({"alg":"EdDSA", "kid":"provider-key"});
                let signed = format!("{}.{}", URL_SAFE_NO_PAD.encode(header.to_string()), URL_SAFE_NO_PAD.encode(payload.to_string()));
                let signer = if state.wrong_key { &wrong_key } else { &key };
                let mut tokens = json!({"access_token":"unused", "token_type":"Bearer", "id_token": format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signer.sign(signed.as_bytes())))});
                tokens.as_object_mut().unwrap().extend(state.token_fields.clone());
                tokens
            }
            "https://tokens.example.test/jwks" => {
                assert!(body.is_none());
                json!({"keys":[{"kty":"OKP", "crv":"Ed25519", "kid":"provider-key", "use":"sig", "key_ops":["verify"], "x":URL_SAFE_NO_PAD.encode(key.public_key().as_ref())}]})
            }
            unexpected => panic!("unexpected fixture endpoint {unexpected}"),
        })
    })
}

async fn call(
    router: &Router,
    method: Method,
    path: &str,
    cookie: Option<&str>,
    bearer: Option<&str>,
    body: Option<Value>,
) -> Response {
    let mut request = Request::builder().method(method.clone()).uri(path);
    if method != Method::GET {
        request = request.header(header::ORIGIN, ORIGIN);
    }
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if let Some(bearer) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    let body = if let Some(body) = body {
        request = request.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap()
}

struct Started {
    cookie: String,
    state: String,
}

impl Started {
    async fn read(response: Response, fixture: &Mutex<FixtureState>) -> Self {
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("__Host-jait_auth_oidc="));
        assert!(cookie.contains("; Max-Age=300; Path=/; HttpOnly; SameSite=Lax; Secure"));
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        let url = Url::parse(body["url"].as_str().unwrap()).unwrap();
        assert_eq!(url.host_str(), Some("identity.example.test"));
        assert_eq!(url.path(), "/authorize");
        let params: HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(params["provider"], "fixture");
        assert_eq!(params["response_type"], "code");
        assert_eq!(params["code_challenge_method"], "S256");
        let mut fixture = fixture.lock().unwrap();
        assert_eq!(
            params["scope"],
            if fixture.auto_provision {
                "openid profile"
            } else {
                "openid"
            }
        );
        fixture.nonce = params["nonce"].to_string();
        fixture.challenge = params["code_challenge"].to_string();
        Self {
            cookie,
            state: params["state"].to_string(),
        }
    }

    async fn finish(&self, router: &Router, bearer: Option<&str>, correct_state: bool) -> Response {
        let state = if correct_state {
            &self.state
        } else {
            "unexpected"
        };
        let path = format!("{CALLBACK_PATH}?code=provider+code%2B&iss={ISSUER}&state={state}");
        let response = call(router, Method::GET, &path, Some(&self.cookie), bearer, None).await;
        assert_eq!(response.status(), 303);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        response
    }
}

fn setup(
    allowed_group: Option<&str>,
) -> (Router, Arc<Mutex<FixtureState>>, AuthUser, String, String) {
    let db = Connection::open_in_memory().unwrap();
    db::migrate_database(&db).unwrap();
    let users = UserService::new(&db);
    let user = users.create_user("owner", PASSWORD).unwrap();
    let owner = AuthUser {
        id: user.id,
        username: user.username,
    };
    let token = crate::security::http_auth::sign_auth_token(&owner, SECRET).unwrap();
    let user = users.create_user("different", PASSWORD).unwrap();
    let other = crate::security::http_auth::sign_auth_token(
        &AuthUser {
            id: user.id,
            username: user.username,
        },
        SECRET,
    )
    .unwrap();
    let mut auth = AuthState::new(db, SECRET.into()).unwrap();
    auth.auth_origin = Some(ORIGIN.into());
    auth.cors_origin = ORIGIN.into();
    let provider_state = Arc::new(Mutex::new(FixtureState {
        auto_provision: allowed_group.is_some(),
        ..FixtureState::default()
    }));
    auth.oidc = Some(Arc::new(fixture(provider_state.clone(), allowed_group)));
    (auth.router(), provider_state, owner, token, other)
}

#[tokio::test]
async fn oidc_provisions_an_allowed_member_using_basic_client_auth() {
    let (router, fixture, owner, _, _) = setup(Some("jait-members"));
    fixture.lock().unwrap().basic_only = true;
    for groups in [None, Some(json!("jait-members")), Some(json!(["other"]))] {
        fixture.lock().unwrap().groups = groups;
        let attempt = Started::read(
            call(&router, Method::POST, START, None, None, None).await,
            &fixture,
        )
        .await;
        let denied = attempt.finish(&router, None, true).await;
        assert_eq!(denied.headers()[header::LOCATION], "/?sign-in=failed");
    }

    fixture.lock().unwrap().groups = Some(json!(["jait-members"]));
    let mut members = Vec::new();
    for _ in 0..2 {
        let attempt = Started::read(
            call(&router, Method::POST, START, None, None, None).await,
            &fixture,
        )
        .await;
        let signed_in = attempt.finish(&router, None, true).await;
        assert_eq!(signed_in.headers()[header::LOCATION], "/");
        let token = signed_in
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .find_map(|cookie| {
                cookie
                    .to_str()
                    .ok()?
                    .strip_prefix("jait_token=")?
                    .split(';')
                    .next()
            })
            .unwrap();
        members.push(crate::security::http_auth::verify_auth_token(token, SECRET).unwrap());
    }
    assert_eq!(members[0], members[1]);
    assert_ne!(members[0].id, owner.id);
    assert!(members[0].username.starts_with("owner-"));
}

#[tokio::test]
async fn oidc_links_signs_in_and_unlinks_using_verified_subject_only() {
    let (router, fixture, owner, token, other) = setup(None);
    let begin = call(
        &router,
        Method::POST,
        LINK,
        None,
        Some(&token),
        Some(json!({"password":PASSWORD})),
    )
    .await;
    let attempt = Started::read(begin, &fixture).await;
    assert_eq!(
        attempt.finish(&router, Some(&other), true).await.headers()[header::LOCATION],
        "/settings?tab=general&sign-in=failed"
    );
    assert_eq!(fixture.lock().unwrap().exchanges, 0);
    let begin = call(
        &router,
        Method::POST,
        LINK,
        None,
        Some(&token),
        Some(json!({"password":PASSWORD})),
    )
    .await;
    let attempt = Started::read(begin, &fixture).await;
    let linked = attempt.finish(&router, Some(&token), true).await;
    assert_eq!(
        linked.headers()[header::LOCATION],
        "/settings?tab=general&sign-in=linked"
    );
    assert!(
        linked.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(
        attempt.finish(&router, Some(&token), true).await.headers()[header::LOCATION],
        "/?sign-in=failed"
    );
    let begin = call(
        &router,
        Method::POST,
        LINK,
        None,
        Some(&other),
        Some(json!({"password":PASSWORD})),
    )
    .await;
    let attempt = Started::read(begin, &fixture).await;
    assert_eq!(
        attempt.finish(&router, Some(&other), true).await.headers()[header::LOCATION],
        "/settings?tab=general&sign-in=failed"
    );
    let attempt = Started::read(
        call(&router, Method::POST, START, None, None, None).await,
        &fixture,
    )
    .await;
    let signed_in = attempt.finish(&router, None, true).await;
    assert_eq!(signed_in.headers()[header::LOCATION], "/");
    let cookies: Vec<_> = signed_in
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|cookie| cookie.to_str().unwrap())
        .collect();
    let session = cookies
        .iter()
        .find_map(|cookie| cookie.strip_prefix("jait_token="))
        .unwrap();
    let (session, attributes) = session.split_once(';').unwrap();
    assert!(attributes.contains("; Secure"));
    assert_eq!(
        crate::security::http_auth::verify_auth_token(session, SECRET),
        Some(owner)
    );
    assert_eq!(cookies.len(), 2);
    let attempt = Started::read(
        call(&router, Method::POST, START, None, None, None).await,
        &fixture,
    )
    .await;
    let unlinked = call(
        &router,
        Method::DELETE,
        LINK,
        Some(&attempt.cookie),
        Some(&token),
        Some(json!({"password":PASSWORD})),
    )
    .await;
    assert_eq!(unlinked.status(), 204);
    assert_eq!(
        attempt.finish(&router, None, true).await.headers()[header::LOCATION],
        "/?sign-in=failed"
    );
    let attempt = Started::read(
        call(&router, Method::POST, START, None, None, None).await,
        &fixture,
    )
    .await;
    let signed_out = attempt.finish(&router, None, true).await;
    assert_eq!(signed_out.headers()[header::LOCATION], "/?sign-in=unlinked");
    assert_eq!(
        signed_out
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .count(),
        1
    );
}

#[tokio::test]
async fn oidc_rejects_mismatched_state_nonce_and_signing_key_and_consumes_attempts() {
    let (router, fixture, _, _, _) = setup(None);
    for (state_match, wrong_nonce, wrong_key, exchanges) in [
        (false, false, false, 0),
        (true, true, false, 1),
        (true, false, true, 2),
    ] {
        let attempt = Started::read(
            call(&router, Method::POST, START, None, None, None).await,
            &fixture,
        )
        .await;
        {
            let mut fixture = fixture.lock().unwrap();
            fixture.wrong_nonce = wrong_nonce;
            fixture.wrong_key = wrong_key;
        }
        let failed = attempt.finish(&router, None, state_match).await;
        assert_eq!(failed.headers()[header::LOCATION], "/?sign-in=failed");
        assert_eq!(
            failed.headers().get_all(header::SET_COOKIE).iter().count(),
            1
        );
        let replay = attempt.finish(&router, None, true).await;
        assert_eq!(replay.headers()[header::LOCATION], "/?sign-in=failed");
        assert!(!replay.headers().contains_key(header::SET_COOKIE));
        assert_eq!(fixture.lock().unwrap().exchanges, exchanges);
    }
}

#[tokio::test]
async fn oidc_callback_validates_optional_provider_token_fields() {
    let (router, fixture, _, _, _) = setup(None);
    for (fields, location) in [
        (json!({"expires_in": null}), "/?sign-in=failed"),
        (json!({"expires_in": -1}), "/?sign-in=failed"),
        (json!({"expires_in": "1e999"}), "/?sign-in=failed"),
        (json!({"refresh_token": ""}), "/?sign-in=failed"),
        (json!({"refresh_token": 12}), "/?sign-in=failed"),
        (json!({"scope": ["openid"]}), "/?sign-in=failed"),
        (json!({"scope": null}), "/?sign-in=failed"),
        (json!({"expires_in": 0, "scope": ""}), "/?sign-in=unlinked"),
        (
            json!({"expires_in": "  +6.0e1 seconds", "refresh_token": "refresh", "scope": "openid"}),
            "/?sign-in=unlinked",
        ),
        (json!({"expires_in": [60, "unused"]}), "/?sign-in=unlinked"),
    ] {
        fixture.lock().unwrap().token_fields = fields.as_object().unwrap().clone();
        let attempt = Started::read(
            call(&router, Method::POST, START, None, None, None).await,
            &fixture,
        )
        .await;
        let callback = attempt.finish(&router, None, true).await;
        assert_eq!(callback.headers()[header::LOCATION], location, "{fields}");
        assert_eq!(
            callback
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn oidc_discovery_rejects_untrusted_endpoints_and_recovers() {
    let (router, fixture, _, _, _) = setup(None);
    for endpoint in [
        "https://unlisted.example.test/token",
        "http://tokens.example.test/token",
        "https://user@tokens.example.test/token",
        "https://tokens.example.test/token#fragment",
    ] {
        fixture.lock().unwrap().token_endpoint = Some(endpoint);
        let response = call(&router, Method::POST, START, None, None, None).await;
        assert_eq!(response.status(), 502, "{endpoint}");
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"detail":"The sign-in provider is unavailable"})
        );
    }
    fixture.lock().unwrap().token_endpoint = None;
    Started::read(
        call(&router, Method::POST, START, None, None, None).await,
        &fixture,
    )
    .await;
}
