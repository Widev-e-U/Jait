//! WebAuthn ceremonies for the configured sign-in origin.
use super::{
    AuthState, database_failure, internal_error, no_store, parse_body_with_limit, reauthenticate,
    require_user, response, sign_in_origin_matches, token_response, unavailable,
};
use crate::{
    security::http_auth::AuthUser,
    services::users::{PASSKEY_LIMIT, PasskeyRecord, UserService},
};
use axum::{
    extract::{FromRequest, Request, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use webauthn_kit::{
    AttestationPolicy, AuthenticationParams, COSE_ALG_EDDSA, COSE_ALG_ES256, COSE_ALG_RS256,
    CredentialPolicy, UserVerificationPolicy, ciborium, verify_authentication, verify_registration,
};

const ATTEMPT_SECONDS: u64 = 300;
const MAX_ATTEMPTS: usize = 2048;
const ALGORITHMS: [i32; 3] = [COSE_ALG_EDDSA, COSE_ALG_ES256, COSE_ALG_RS256];

#[derive(Clone, Default)]
pub(super) struct Attempts(Arc<Mutex<HashMap<String, PendingAttempt>>>);

struct PendingAttempt {
    expires: Instant,
    challenge: [u8; 32],
    enrollment: Option<Enrollment>,
}

struct Enrollment {
    user_id: String,
    verified_hash: String,
    label: String,
}

#[derive(Clone, Copy)]
enum Kind {
    Registration,
    Login,
}

impl Kind {
    fn matches(self, attempt: &PendingAttempt) -> bool {
        matches!(self, Self::Registration) == attempt.enrollment.is_some()
    }
}

pub(super) struct CeremonyRequest {
    origin: url::Url,
    headers: HeaderMap,
    body: Value,
}

pub(super) struct CeremonyRejection(Box<Response>);

impl IntoResponse for CeremonyRejection {
    fn into_response(self) -> Response {
        *self.0
    }
}

impl FromRequest<AuthState> for CeremonyRequest {
    type Rejection = CeremonyRejection;

    async fn from_request(request: Request, state: &AuthState) -> Result<Self, Self::Rejection> {
        let (parts, body) = request.into_parts();
        if !sign_in_origin_matches(state, &parts.headers) {
            return Err(CeremonyRejection(Box::new(detail(
                403,
                "Invalid sign-in origin",
            ))));
        }
        let origin = state
            .auth_origin
            .as_deref()
            .and_then(|origin| url::Url::parse(origin).ok())
            .ok_or_else(|| CeremonyRejection(Box::new(no_store(internal_error()))))?;
        let body = parse_body_with_limit(body, &parts.headers, 64 * 1024)
            .await
            .map_err(|error| CeremonyRejection(Box::new(no_store(*error))))?;
        Ok(Self {
            origin,
            headers: parts.headers,
            body,
        })
    }
}

impl CeremonyRequest {
    fn rp_id(&self) -> &str {
        self.origin
            .host_str()
            .expect("validated HTTP sign-in origin")
    }

    fn cookie_name(&self, kind: Kind) -> &'static str {
        match (self.origin.scheme() == "https", kind) {
            (true, Kind::Registration) => "__Host-jait_auth_registration",
            (true, Kind::Login) => "__Host-jait_auth_passkey",
            (false, Kind::Registration) => "jait_auth_registration",
            (false, Kind::Login) => "jait_auth_passkey",
        }
    }

    fn attempt_id(&self, kind: Kind) -> Option<&str> {
        let name = self.cookie_name(kind);
        self.headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok())
            .flat_map(|header| header.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    }

    fn cookie(&self, kind: Kind, id: &str, max_age: u64) -> HeaderValue {
        let name = self.cookie_name(kind);
        let secure = if self.origin.scheme() == "https" {
            "; Secure"
        } else {
            ""
        };
        format!("{name}={id}; Max-Age={max_age}; Path=/; HttpOnly; SameSite=Lax{secure}")
            .parse()
            .expect("constant cookie attributes and base64url ID")
    }

    fn begin(
        &self,
        state: &AuthState,
        kind: Kind,
        enrollment: Option<Enrollment>,
        options: impl FnOnce(String) -> Value,
    ) -> Response {
        let mut nonce = [0; 64];
        if getrandom::fill(&mut nonce).is_err() {
            return no_store(internal_error());
        }
        let (challenge, id) = nonce.split_at(32);
        let id = URL_SAFE_NO_PAD.encode(id);
        let now = Instant::now();
        {
            let mut attempts = state
                .passkey_attempts
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(previous) = self.attempt_id(kind)
                && attempts
                    .get(previous)
                    .is_some_and(|entry| kind.matches(entry))
            {
                attempts.remove(previous);
            }
            attempts.retain(|_, entry| entry.expires > now);
            if attempts.len() >= MAX_ATTEMPTS {
                return detail(429, "Too many sign-in requests");
            }
            attempts.insert(
                id.clone(),
                PendingAttempt {
                    expires: now + Duration::from_secs(ATTEMPT_SECONDS),
                    challenge: challenge.try_into().expect("fixed challenge length"),
                    enrollment,
                },
            );
        }
        with_cookie(
            no_store(response(200, options(URL_SAFE_NO_PAD.encode(challenge)))),
            self.cookie(kind, &id, ATTEMPT_SECONDS),
        )
    }

    fn consume(&self, state: &AuthState, kind: Kind) -> Option<(PendingAttempt, HeaderValue)> {
        let id = self.attempt_id(kind)?;
        let mut attempts = state
            .passkey_attempts
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !kind.matches(attempts.get(id)?) {
            return None;
        }
        Some((
            attempts.remove(id).expect("entry under the same lock"),
            self.cookie(kind, "", 0),
        ))
    }
}

fn detail(status: u16, text: &str) -> Response {
    no_store(response(status, json!({"detail":text})))
}

fn with_cookie(mut result: Response, cookie: HeaderValue) -> Response {
    result.headers_mut().append(header::SET_COOKIE, cookie);
    result
}

pub(super) async fn register_options(
    State(state): State<AuthState>,
    request: CeremonyRequest,
) -> Response {
    let user = match require_user(&state, &request.headers).await {
        Ok(user) => user,
        Err(error) => return no_store(*error),
    };
    let verified_hash = match reauthenticate(&state, &user, &request.body).await {
        Ok(hash) => hash,
        Err(error) => return no_store(*error),
    };
    let owner = user.id.clone();
    let credentials = match state
        .with_database(move |db| Ok(UserService::new(db).list_passkeys(&owner)?))
        .await
    {
        Ok(credentials) => credentials,
        Err(error) => return no_store(database_failure(&error)),
    };
    if credentials.len() >= PASSKEY_LIMIT {
        return detail(409, "Passkey limit reached");
    }
    let label = crate::text::js_trim(request.body["label"].as_str().unwrap_or(""));
    let label = if label.is_empty() {
        "Passkey".into()
    } else {
        String::from_utf16_lossy(&label.encode_utf16().take(80).collect::<Vec<_>>())
    };
    let user_handle = URL_SAFE_NO_PAD.encode(user.id.as_bytes());
    let enrollment = Enrollment {
        user_id: user.id,
        verified_hash,
        label,
    };
    request.begin(&state, Kind::Registration, Some(enrollment), |challenge| {
        let parameters: Vec<_> = ALGORITHMS.iter().map(|alg| json!({"type":"public-key","alg":alg})).collect();
        let excluded: Vec<_> = credentials.iter().map(|entry| json!({"type":"public-key","id":entry.id})).collect();
        json!({
            "challenge":challenge,
            "rp":{"name":"Jait","id":request.rp_id()},
            "user":{"id":user_handle,"name":user.username,"displayName":""},
            "pubKeyCredParams":parameters,"timeout":60000,"attestation":"none",
            "excludeCredentials":excluded,
            "authenticatorSelection":{"residentKey":"required","userVerification":"required","requireResidentKey":true},
            "extensions":{"credProps":true},"hints":[],
        })
    })
}

pub(super) async fn register_verify(
    State(state): State<AuthState>,
    request: CeremonyRequest,
) -> Response {
    let user = match require_user(&state, &request.headers).await {
        Ok(user) => user,
        Err(error) => return no_store(*error),
    };
    let Some((attempt, cookie)) = request.consume(&state, Kind::Registration) else {
        return detail(400, "Start passkey enrollment again");
    };
    let result = match attempt.enrollment {
        Some(enrollment) if attempt.expires > Instant::now() && enrollment.user_id == user.id => {
            finish_registration(&state, request, enrollment, attempt.challenge).await
        }
        _ => detail(400, "Start passkey enrollment again"),
    };
    with_cookie(result, cookie)
}

pub(super) async fn login_options(
    State(state): State<AuthState>,
    request: CeremonyRequest,
) -> Response {
    request.begin(&state, Kind::Login, None, |challenge| {
        json!({"rpId":request.rp_id(),"challenge":challenge,"timeout":60000,"userVerification":"required"})
    })
}

pub(super) async fn login_verify(
    State(state): State<AuthState>,
    request: CeremonyRequest,
) -> Response {
    let Some((attempt, cookie)) = request.consume(&state, Kind::Login) else {
        return login_failed();
    };
    let result = if attempt.expires > Instant::now() {
        finish_login(&state, request, attempt.challenge).await
    } else {
        login_failed()
    };
    with_cookie(result, cookie)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Credential<T> {
    id: String,
    raw_id: String,
    #[serde(rename = "type")]
    credential_type: String,
    response: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attestation {
    #[serde(rename = "clientDataJSON")]
    client_data: String,
    attestation_object: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assertion {
    #[serde(rename = "clientDataJSON")]
    client_data: String,
    authenticator_data: String,
    signature: String,
    user_handle: String,
}

impl<T: serde::de::DeserializeOwned> Credential<T> {
    fn parse(body: Value) -> Option<Self> {
        let credential: Self = serde_json::from_value(body).ok()?;
        (credential.credential_type == "public-key"
            && credential.id == credential.raw_id
            && !credential.id.is_empty()
            && URL_SAFE_NO_PAD.decode(&credential.id).is_ok())
        .then_some(credential)
    }
}

fn verification_policy() -> CredentialPolicy {
    CredentialPolicy {
        user_verification: UserVerificationPolicy::Required,
        allowed_algorithms: ALGORITHMS.to_vec(),
        ..CredentialPolicy::default()
    }
}

async fn finish_registration(
    state: &AuthState,
    request: CeremonyRequest,
    enrollment: Enrollment,
    challenge: [u8; 32],
) -> Response {
    let rp_id = request.rp_id().to_owned();
    let origin = request.origin.origin().ascii_serialization();
    let failed = || detail(400, "Passkey enrollment failed");
    let Some(credential) = Credential::<Attestation>::parse(request.body) else {
        return failed();
    };
    let verified = state
        .passwords
        .run(move || {
            let attestation = credential.response;
            let (counter, key_length) = registration_data(&attestation.attestation_object)?;
            let mut result = verify_registration(
                &challenge,
                &attestation.client_data,
                &attestation.attestation_object,
                "",
                &rp_id,
                &[origin],
                &AttestationPolicy::strict(),
                &verification_policy(),
            )
            .ok()?;
            // WebAuthn Kit includes any extension data after the COSE map.
            result.public_key_cose.truncate(key_length);
            (credential.id == result.credential_id
                && (!result.backup_state || result.backup_eligible))
                .then_some((result, counter))
        })
        .await;
    let (result, counter) = match verified {
        Ok(Some(verified)) => verified,
        Ok(None) => return failed(),
        Err(_) => return no_store(unavailable()),
    };
    let key = PasskeyRecord {
        id: result.credential_id,
        user_id: enrollment.user_id,
        public_key: URL_SAFE_NO_PAD.encode(result.public_key_cose),
        counter,
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    };
    let id = key.id.clone();
    match state
        .with_database(move |db| {
            Ok(UserService::new(db).add_passkey(
                &key,
                &enrollment.label,
                &enrollment.verified_hash,
            )?)
        })
        .await
    {
        Ok(true) => no_store(response(201, json!({"id":id}))),
        Ok(false) => detail(409, "Passkey already registered or limit reached"),
        Err(error) => no_store(database_failure(&error)),
    }
}

fn registration_data(attestation: &str) -> Option<(u32, usize)> {
    use ciborium::Value::{Bytes, Map, Text};

    let bytes = URL_SAFE_NO_PAD.decode(attestation).ok()?;
    let mut remaining = bytes.as_slice();
    let Map(entries) = ciborium::de::from_reader_with_recursion_limit(&mut remaining, 32).ok()?
    else {
        return None;
    };
    if !remaining.is_empty() {
        return None;
    }
    // The verifier validates this same authenticator data. Reject duplicate fields so
    // both reads necessarily identify the same bytes. The counter follows RP hash + flags.
    let unique = |name| {
        let mut matches = entries
            .iter()
            .filter_map(|(key, value)| (key.as_text() == Some(name)).then_some(value));
        let value = matches.next()?;
        matches.next().is_none().then_some(value)
    };
    let (Bytes(data), Text(format), Map(statement)) =
        (unique("authData")?, unique("fmt")?, unique("attStmt")?)
    else {
        return None;
    };
    if format == "none" && !statement.is_empty() {
        return None;
    }
    let flags = *data.get(32)?;
    if flags & ATTESTED_CREDENTIAL_DATA == 0 {
        return None;
    }
    let counter = u32::from_be_bytes(data.get(33..37)?.try_into().ok()?);
    // The fixed header and AAGUID are followed by the two-byte credential ID length.
    let id_length = usize::from(u16::from_be_bytes(data.get(53..55)?.try_into().ok()?));
    let key_and_extensions = data.get(55 + id_length..)?;
    let mut extensions = key_and_extensions;
    read_cbor_map(&mut extensions)?;
    let key_length = key_and_extensions.len() - extensions.len();
    validate_extensions(flags, extensions)?;
    Some((counter, key_length))
}

const ATTESTED_CREDENTIAL_DATA: u8 = 0x40;
const EXTENSION_DATA: u8 = 0x80;

fn read_cbor_map(remaining: &mut &[u8]) -> Option<()> {
    let ciborium::Value::Map(_) =
        ciborium::de::from_reader_with_recursion_limit(remaining, 32).ok()?
    else {
        return None;
    };
    Some(())
}

fn validate_extensions(flags: u8, mut remaining: &[u8]) -> Option<()> {
    if flags & EXTENSION_DATA != 0 {
        read_cbor_map(&mut remaining)?;
    }
    remaining.is_empty().then_some(())
}

fn validate_assertion_data(data: &str) -> Option<()> {
    let data = URL_SAFE_NO_PAD.decode(data).ok()?;
    let flags = *data.get(32)?;
    if flags & ATTESTED_CREDENTIAL_DATA != 0 {
        return None;
    }
    validate_extensions(flags, data.get(37..)?)
}

fn login_failed() -> Response {
    detail(401, "Passkey sign-in failed")
}

async fn finish_login(
    state: &AuthState,
    request: CeremonyRequest,
    challenge: [u8; 32],
) -> Response {
    let rp_id = request.rp_id().to_owned();
    let rp_origins = vec![request.origin.origin().ascii_serialization()];
    let Some(credential) = Credential::<Assertion>::parse(request.body) else {
        return login_failed();
    };
    let credential_id = credential.id;
    let key = match state
        .with_database(move |db| Ok(UserService::new(db).find_passkey(&credential_id)?))
        .await
    {
        Ok(Some(key)) => key,
        Ok(None) => return login_failed(),
        Err(error) => return no_store(database_failure(&error)),
    };
    let assertion = credential.response;
    if assertion.user_handle != URL_SAFE_NO_PAD.encode(key.user_id.as_bytes()) {
        return login_failed();
    }
    let Ok(public_key_cose) = URL_SAFE_NO_PAD.decode(&key.public_key) else {
        return login_failed();
    };
    let params = AuthenticationParams {
        challenge_bytes: challenge.to_vec(),
        client_data_json_b64: assertion.client_data,
        authenticator_data_b64: assertion.authenticator_data,
        signature_b64: assertion.signature,
        credential_id_b64: key.id.clone(),
        public_key_cose,
        current_sign_count: key.counter,
        allowed_credential_ids: vec![key.id.clone()],
        rp_id,
        rp_origins,
        policy: verification_policy(),
    };
    let counter = match state
        .passwords
        .run(move || {
            validate_assertion_data(&params.authenticator_data_b64)?;
            verify_authentication(&params).ok()
        })
        .await
    {
        Ok(Some(result)) if !result.backup_state || result.backup_eligible => result.new_sign_count,
        Ok(_) => return login_failed(),
        Err(_) => return no_store(unavailable()),
    };
    // Authenticators without a counter use zero. Any nonzero counter must advance.
    if (counter != 0 || key.counter != 0) && counter <= key.counter {
        return login_failed();
    }
    match state
        .with_database(move |db| {
            let users = UserService::new(db);
            if !users.update_passkey_counter(&key, counter)? {
                return Ok(None);
            }
            Ok(users.find_by_id(&key.user_id)?)
        })
        .await
    {
        Ok(Some(user)) => no_store(
            token_response(
                AuthUser {
                    id: user.id,
                    username: user.username,
                },
                state,
            )
            .unwrap_or_else(|_| internal_error()),
        ),
        Ok(None) => login_failed(),
        Err(error) => no_store(database_failure(&error)),
    }
}
