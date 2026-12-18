//! The OIDC client only sends requests to endpoints belonging to the configured issuer.
use super::OidcSettings;
use crate::security::{http_auth::current_timestamp, ssrf_guard::SsrfGuard};
use aws_lc_rs::signature;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use url::Url;

const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const WELL_KNOWN: &str = "/.well-known/openid-configuration";
const KEY_CACHE_TTL: Duration = Duration::from_secs(300);
const KEY_ROTATION_DELAY: Duration = Duration::from_secs(60);
const CLOCK_TOLERANCE_SECONDS: f64 = 30.0;

type Result<T> = std::result::Result<T, ProviderError>;

#[derive(Debug)]
pub(super) enum ProviderError {
    InvalidResponse,
    UnknownKey,
}
use ProviderError::{InvalidResponse, UnknownKey};

#[cfg(test)]
type Fixture = dyn Fn(Url, Option<String>, Option<String>) -> Result<Value> + Send + Sync;

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    id_token_signing_alg_values_supported: Option<Vec<String>>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
}

pub(in crate::routes::auth) struct Provider {
    pub(super) settings: OidcSettings,
    issuer_url: Url,
    guard: SsrfGuard,
    discovery: Mutex<Option<Arc<Discovery>>>,
    jwks: Mutex<Option<(Instant, KeySet)>>,
    #[cfg(test)]
    fixture: Option<Box<Fixture>>,
}

pub(super) struct VerifiedIdentity {
    pub(super) subject: String,
    pub(super) preferred_username: Option<String>,
}

impl Provider {
    pub(in crate::routes::auth) fn new(settings: OidcSettings) -> Self {
        let issuer_url = Url::parse(&settings.issuer).expect("validated OIDC issuer");
        let mut allowed_hosts = settings.endpoint_hosts.clone();
        allowed_hosts.push(
            issuer_url
                .host_str()
                .expect("HTTPS issuer has a host")
                .trim_matches(['[', ']'])
                .to_owned(),
        );
        Self {
            settings,
            issuer_url,
            guard: SsrfGuard {
                allowed_hosts,
                ..SsrfGuard::default()
            },
            discovery: Mutex::new(None),
            jwks: Mutex::new(None),
            #[cfg(test)]
            fixture: None,
        }
    }

    pub(in crate::routes::auth) fn appearance(&self) -> Value {
        self.settings.appearance()
    }

    pub(in crate::routes::auth) fn issuer(&self) -> &str {
        &self.settings.issuer
    }

    #[cfg(test)]
    pub(super) fn with_fixture(
        mut self,
        fixture: impl Fn(Url, Option<String>, Option<String>) -> Result<Value> + Send + Sync + 'static,
    ) -> Self {
        self.fixture = Some(Box::new(fixture));
        self
    }

    fn endpoint(&self, raw: &str) -> Result<Url> {
        let url = self.guard.validate(raw).map_err(|_| InvalidResponse)?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(InvalidResponse);
        }
        Ok(url)
    }

    async fn discover(&self) -> Result<Arc<Discovery>> {
        let mut cache = self.discovery.lock().await;
        if let Some(discovery) = &*cache {
            return Ok(discovery.clone());
        }
        let mut url = self.issuer_url.clone();
        if !url.path().contains("/.well-known/") {
            let path = format!("{}{WELL_KNOWN}", url.path().trim_end_matches('/'));
            url.set_path(&path);
        }
        let discovery: Discovery = self.request_json(url, None, None).await?;
        // The reference also compares the final verified token's issuer to the configured value.
        if discovery.issuer != self.settings.issuer {
            return Err(InvalidResponse);
        }
        for endpoint in [
            &discovery.authorization_endpoint,
            &discovery.token_endpoint,
            &discovery.jwks_uri,
        ] {
            self.endpoint(endpoint)?;
        }
        let discovery = Arc::new(discovery);
        *cache = Some(discovery.clone());
        Ok(discovery)
    }

    pub(super) async fn authorization_url(
        &self,
        redirect_uri: &str,
        state: &str,
        nonce: &str,
        verifier: &str,
    ) -> Result<Url> {
        let discovery = self.discover().await?;
        let mut url = self.endpoint(&discovery.authorization_endpoint)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
        url.query_pairs_mut().extend_pairs([
            ("redirect_uri", redirect_uri),
            (
                "scope",
                if self.settings.auto_provision {
                    "openid profile"
                } else {
                    "openid"
                },
            ),
            ("state", state),
            ("nonce", nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("client_id", &self.settings.client_id),
            ("response_type", "code"),
        ]);
        Ok(url)
    }

    pub(super) async fn verified_identity(
        &self,
        query: &str,
        redirect_uri: &str,
        state: &str,
        nonce: &str,
        verifier: &str,
    ) -> Result<VerifiedIdentity> {
        let discovery = self.discover().await?;
        let code = callback_code(query, &discovery, state)?;
        let (body, authorization) = {
            let mut body = url::form_urlencoded::Serializer::new(String::new());
            body.extend_pairs([
                ("grant_type", "authorization_code"),
                ("redirect_uri", redirect_uri),
                ("code", &code),
                ("code_verifier", verifier),
            ]);
            let methods = discovery.token_endpoint_auth_methods_supported.as_deref();
            let authorization = if methods
                .is_none_or(|methods| methods.iter().any(|m| m == "client_secret_post"))
            {
                body.append_pair("client_id", &self.settings.client_id)
                    .append_pair("client_secret", &self.settings.client_secret);
                None
            } else if methods
                .is_some_and(|methods| methods.iter().any(|m| m == "client_secret_basic"))
            {
                let encode = |value: &str| {
                    url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
                };
                let credentials = format!(
                    "{}:{}",
                    encode(&self.settings.client_id),
                    encode(&self.settings.client_secret)
                );
                Some(format!("Basic {}", STANDARD.encode(credentials)))
            } else {
                return Err(InvalidResponse);
            };
            (body.finish(), authorization)
        };
        let token_endpoint = self.endpoint(&discovery.token_endpoint)?;
        let tokens: TokenResponse = self
            .request_json(token_endpoint, Some(body), authorization)
            .await?;
        tokens.validate()?;
        let token = IdToken::parse(&tokens.id_token, &discovery)?;
        let subject = token.subject(&self.settings, nonce, current_timestamp() as f64)?;
        self.verify_signature(&token, &discovery).await?;
        if let Some(group) = &self.settings.allowed_group
            && !token.claims["groups"]
                .as_array()
                .is_some_and(|groups| groups.iter().any(|entry| entry.as_str() == Some(group)))
        {
            return Err(InvalidResponse);
        }
        Ok(VerifiedIdentity {
            subject: subject.to_owned(),
            preferred_username: token.claims["preferred_username"]
                .as_str()
                .map(str::to_owned),
        })
    }

    async fn verify_signature(&self, token: &IdToken<'_>, discovery: &Discovery) -> Result<()> {
        let mut cache = self.jwks.lock().await;
        if let Some((loaded, keys)) = &*cache
            && loaded.elapsed() < KEY_CACHE_TTL
        {
            match token.verify(keys) {
                Err(UnknownKey) if loaded.elapsed() >= KEY_ROTATION_DELAY => {}
                verified => return verified,
            }
        }
        let endpoint = self.endpoint(&discovery.jwks_uri)?;
        let keys: KeySet = self.request_json(endpoint, None, None).await?;
        let verified = token.verify(&keys);
        *cache = Some((Instant::now(), keys));
        verified
    }

    async fn request_json<T: serde::de::DeserializeOwned>(
        &self,
        url: Url,
        form: Option<String>,
        authorization: Option<String>,
    ) -> Result<T> {
        let url = self.endpoint(url.as_str())?;
        #[cfg(test)]
        if let Some(fixture) = &self.fixture {
            return serde_json::from_value(fixture(url, form, authorization)?)
                .map_err(|_| InvalidResponse);
        }
        let bytes = tokio::time::timeout(REQUEST_TIMEOUT, request(url, form, authorization))
            .await
            .map_err(|_| InvalidResponse)??;
        serde_json::from_slice(&bytes).map_err(|_| InvalidResponse)
    }
}

async fn request(url: Url, form: Option<String>, authorization: Option<String>) -> Result<Vec<u8>> {
    let host = url
        .host_str()
        .ok_or(InvalidResponse)?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().ok_or(InvalidResponse)?;
    let addresses: Vec<_> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| InvalidResponse)?
        .collect();
    check_addresses(&addresses)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .resolve_to_addrs(host, &addresses)
        .build()
        .map_err(|_| InvalidResponse)?;
    let request = match form {
        Some(form) => client
            .post(url)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(form),
        None => client.get(url),
    };
    let request = match authorization {
        Some(value) => request.header(reqwest::header::AUTHORIZATION, value),
        None => request,
    };
    let mut response = request
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| InvalidResponse)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(InvalidResponse);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| InvalidResponse)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(InvalidResponse);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn check_addresses(addresses: &[SocketAddr]) -> Result<()> {
    if addresses.is_empty() || addresses.len() > 64 {
        return Err(InvalidResponse);
    }
    let guard = SsrfGuard::default();
    for address in addresses {
        guard
            .validate(&format!("https://{address}/"))
            .map_err(|_| InvalidResponse)?;
    }
    Ok(())
}

fn callback_code(query: &str, discovery: &Discovery, expected_state: &str) -> Result<String> {
    let mut fields = [
        "code", "state", "iss", "error", "response", "id_token", "token",
    ]
    .map(|name| (name, None));
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if let Some((_, field)) = fields.iter_mut().find(|(key, _)| *key == name)
            && field.replace(value).is_some()
        {
            return Err(InvalidResponse);
        }
    }
    let [code, state, issuer, error, jarm, id_token, token] = fields.map(|(_, value)| value);
    let issuer = issuer.as_deref().filter(|value| !value.is_empty());
    if state.as_deref() != Some(expected_state)
        || (discovery.authorization_response_iss_parameter_supported && issuer.is_none())
        || issuer.is_some_and(|value| value != discovery.issuer)
        || error.is_some_and(|value| !value.is_empty())
        || jarm.is_some_and(|value| !value.is_empty())
        || id_token.is_some()
        || token.is_some()
    {
        return Err(InvalidResponse);
    }
    code.filter(|value| !value.is_empty())
        .map(|value| value.into_owned())
        .ok_or(InvalidResponse)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    token_type: String,
    id_token: String,
    #[serde(flatten)]
    additional_fields: Map<String, Value>,
}

impl TokenResponse {
    fn validate(&self) -> Result<()> {
        let fields = &self.additional_fields;
        let lifetime_valid = fields.get("expires_in").is_none_or(|value| {
            token_lifetime(value).is_some_and(|seconds| seconds.is_finite() && seconds >= 0.0)
        });
        let refresh_token_valid = fields
            .get("refresh_token")
            .is_none_or(|value| value.as_str().is_some_and(|token| !token.is_empty()));
        let scope_valid = fields.get("scope").is_none_or(Value::is_string);
        if self.access_token.is_empty()
            || !(self.token_type.eq_ignore_ascii_case("bearer")
                || self.token_type.eq_ignore_ascii_case("dpop"))
            || !lifetime_valid
            || !refresh_token_valid
            || !scope_valid
        {
            return Err(InvalidResponse);
        }
        Ok(())
    }
}

// oauth4webapi uses JavaScript parseFloat for non-numeric expires_in values.
// A numeric prefix can be followed by text, including an array's next item.
fn token_lifetime(value: &Value) -> Option<f64> {
    static NUMBER_PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?")
            .expect("valid numeric prefix pattern")
    });
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(value) => {
            let value = value.trim_start_matches(|c: char| {
                (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
            });
            NUMBER_PREFIX.find(value)?.as_str().parse().ok()
        }
        Value::Array(values) => token_lifetime(values.first()?),
        _ => None,
    }
}

#[derive(Deserialize)]
struct KeySet {
    keys: Vec<Value>,
}

struct IdToken<'a> {
    algorithm: String,
    key_id: Option<String>,
    signed: &'a [u8],
    signature: Vec<u8>,
    claims: Value,
}

impl<'a> IdToken<'a> {
    fn parse(token: &'a str, discovery: &Discovery) -> Result<Self> {
        let (signed, signature) = token.rsplit_once('.').ok_or(InvalidResponse)?;
        let (header, claims) = signed.split_once('.').ok_or(InvalidResponse)?;
        let header: Value =
            serde_json::from_slice(&decode(header)?).map_err(|_| InvalidResponse)?;
        let algorithm = header["alg"].as_str().ok_or(InvalidResponse)?;
        let advertised = discovery.id_token_signing_alg_values_supported.as_deref();
        if header.get("crit").is_some()
            || !advertised.map_or(algorithm == "RS256", |values| {
                values.iter().any(|value| value == algorithm)
            })
        {
            return Err(InvalidResponse);
        }
        let key_id = header
            .get("kid")
            .map(|kid| kid.as_str().ok_or(InvalidResponse))
            .transpose()?;
        Ok(Self {
            algorithm: algorithm.to_owned(),
            key_id: key_id.map(str::to_owned),
            signed: signed.as_bytes(),
            signature: decode(signature)?,
            claims: serde_json::from_slice(&decode(claims)?).map_err(|_| InvalidResponse)?,
        })
    }

    fn subject(&self, settings: &OidcSettings, nonce: &str, now: f64) -> Result<&str> {
        let claims = &self.claims;
        let audience = &claims["aud"];
        let valid_audience = if let Some(audiences) = audience.as_array() {
            audiences
                .iter()
                .any(|value| value.as_str() == Some(settings.client_id.as_str()))
                && (audiences.len() == 1
                    || claims["azp"].as_str() == Some(settings.client_id.as_str()))
        } else {
            audience.as_str() == Some(settings.client_id.as_str())
        };
        if claims["iss"].as_str() != Some(settings.issuer.as_str())
            || claims["nonce"].as_str() != Some(nonce)
            || !valid_audience
            || claims["exp"]
                .as_f64()
                .is_none_or(|value| value <= now - CLOCK_TOLERANCE_SECONDS)
            || !claims["iat"].is_number()
            || claims.get("nbf").is_some_and(|value| {
                value
                    .as_f64()
                    .is_none_or(|time| time > now + CLOCK_TOLERANCE_SECONDS)
            })
            || claims
                .get("auth_time")
                .is_some_and(|value| value.as_f64().is_none_or(|time| time < 0.0))
        {
            return Err(InvalidResponse);
        }
        claims["sub"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or(InvalidResponse)
    }

    fn verify(&self, keys: &KeySet) -> Result<()> {
        use signature::*;
        let (key_type, curve) = match self.algorithm.as_str() {
            "RS256" | "RS384" | "RS512" | "PS256" | "PS384" | "PS512" => ("RSA", None),
            "ES256" => ("EC", Some("P-256")),
            "ES384" => ("EC", Some("P-384")),
            "ES512" => ("EC", Some("P-521")),
            "EdDSA" | "Ed25519" => ("OKP", Some("Ed25519")),
            "ML-DSA-44" | "ML-DSA-65" | "ML-DSA-87" => ("AKP", None),
            _ => return Err(InvalidResponse),
        };
        let mut applicable = keys.keys.iter().filter(|key| {
            key["kty"].as_str() == Some(key_type)
                && curve.is_none_or(|curve| key["crv"].as_str() == Some(curve))
                && self
                    .key_id
                    .as_deref()
                    .is_none_or(|kid| key["kid"].as_str() == Some(kid))
                && key
                    .get("alg")
                    .is_none_or(|value| value.as_str() == Some(&self.algorithm))
                && key
                    .get("use")
                    .is_none_or(|value| value.as_str() == Some("sig"))
                && key.get("key_ops").is_none_or(|ops| {
                    ops.as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op.as_str() == Some("verify")))
                })
        });
        let key = applicable.next().ok_or(UnknownKey)?;
        if applicable.next().is_some() {
            return Err(InvalidResponse);
        }
        let component = |name| decode(key[name].as_str().ok_or(InvalidResponse)?);
        let rsa = |algorithm| {
            RsaPublicKeyComponents {
                n: component("n")?,
                e: component("e")?,
            }
            .verify(algorithm, self.signed, &self.signature)
            .map_err(|_| InvalidResponse)
        };
        let ec = |algorithm, coordinate_len| {
            let x = component("x")?;
            let y = component("y")?;
            if x.len() != coordinate_len || y.len() != coordinate_len {
                return Err(InvalidResponse);
            }
            let public_key = [vec![4], x, y].concat();
            UnparsedPublicKey::new(algorithm, public_key)
                .verify(self.signed, &self.signature)
                .map_err(|_| InvalidResponse)
        };
        let other = |algorithm: &'static dyn VerificationAlgorithm, name| {
            UnparsedPublicKey::new(algorithm, component(name)?)
                .verify(self.signed, &self.signature)
                .map_err(|_| InvalidResponse)
        };
        match self.algorithm.as_str() {
            "RS256" => rsa(&RSA_PKCS1_2048_8192_SHA256),
            "RS384" => rsa(&RSA_PKCS1_2048_8192_SHA384),
            "RS512" => rsa(&RSA_PKCS1_2048_8192_SHA512),
            "PS256" => rsa(&RSA_PSS_2048_8192_SHA256),
            "PS384" => rsa(&RSA_PSS_2048_8192_SHA384),
            "PS512" => rsa(&RSA_PSS_2048_8192_SHA512),
            "ES256" => ec(&ECDSA_P256_SHA256_FIXED, 32),
            "ES384" => ec(&ECDSA_P384_SHA384_FIXED, 48),
            "ES512" => ec(&ECDSA_P521_SHA512_FIXED, 66),
            "EdDSA" | "Ed25519" => other(&ED25519, "x"),
            "ML-DSA-44" => other(&ML_DSA_44, "pub"),
            "ML-DSA-65" => other(&ML_DSA_65, "pub"),
            "ML-DSA-87" => other(&ML_DSA_87, "pub"),
            _ => Err(InvalidResponse),
        }
    }
}

fn decode(value: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(value).map_err(|_| InvalidResponse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::{rand::SystemRandom, rsa::KeySize, signature::KeyPair};
    use rsa::pkcs1::{RsaPublicKeyRef, der::Decode};
    use serde_json::json;

    #[test]
    fn verifies_rs256_with_jwk_components_and_default_discovery_algorithm() {
        let issuer = "https://identity.example.test";
        let discovery = Discovery {
            issuer: issuer.into(),
            authorization_endpoint: format!("{issuer}/authorize"),
            token_endpoint: format!("{issuer}/token"),
            jwks_uri: format!("{issuer}/jwks"),
            id_token_signing_alg_values_supported: None,
            token_endpoint_auth_methods_supported: None,
            authorization_response_iss_parameter_supported: false,
        };
        let settings = OidcSettings {
            issuer: issuer.into(),
            client_id: "client".into(),
            client_secret: "unused".into(),
            label: None,
            endpoint_hosts: vec![],
            allowed_group: None,
            auto_provision: false,
        };
        let key = signature::RsaKeyPair::generate(KeySize::Rsa2048).unwrap();
        let public_key = RsaPublicKeyRef::from_der(key.public_key().as_ref()).unwrap();
        let keys = KeySet {
            keys: vec![json!({
                "kid": "provider-key",
                "kty": "RSA",
                "alg": "RS256",
                "n": URL_SAFE_NO_PAD.encode(public_key.modulus.as_bytes()),
                "e": URL_SAFE_NO_PAD.encode(public_key.public_exponent.as_bytes()),
            })],
        };
        let header = json!({"alg":"RS256", "kid":"provider-key"});
        let claims = json!({"iss":issuer, "sub":"subject", "aud":"client",
            "nonce":"nonce", "iat":100, "exp":160});
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(claims.to_string()),
        );
        let mut signature_bytes = vec![0; key.public_modulus_len()];
        key.sign(
            &signature::RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            signed.as_bytes(),
            &mut signature_bytes,
        )
        .unwrap();
        let raw = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature_bytes));
        let token = IdToken::parse(&raw, &discovery).unwrap();
        assert_eq!(token.subject(&settings, "nonce", 120.0).unwrap(), "subject");
        assert!(token.verify(&keys).is_ok());
    }
}
