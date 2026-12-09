//! WebAuthn ceremonies for the configured sign-in origin.
use super::{
    AuthState, database_failure, internal_error, no_store, reauthenticate, require_user, response,
    sign_in::{Attempt, Kind, SignInRequest, detail, with_cookie},
    token_response, unavailable,
};
use crate::{
    security::http_auth::AuthUser,
    services::users::{PASSKEY_LIMIT, PasskeyRecord, UserService},
};
use axum::{extract::State, response::Response};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use webauthn_kit::{
    AttestationPolicy, AuthenticationParams, COSE_ALG_EDDSA, COSE_ALG_ES256, COSE_ALG_RS256,
    CredentialPolicy, UserVerificationPolicy, ciborium, verify_authentication, verify_registration,
};

const ALGORITHMS: [i32; 3] = [COSE_ALG_EDDSA, COSE_ALG_ES256, COSE_ALG_RS256];

pub(super) struct Enrollment {
    user_id: String,
    verified_hash: String,
    label: String,
}

fn challenge() -> Option<[u8; 32]> {
    let mut challenge = [0; 32];
    getrandom::fill(&mut challenge).ok()?;
    Some(challenge)
}

impl SignInRequest {
    fn rp_id(&self) -> &str {
        self.origin
            .host_str()
            .expect("validated HTTP sign-in origin")
    }
}

pub(super) async fn register_options(
    State(state): State<AuthState>,
    request: SignInRequest,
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
    let Some(challenge) = challenge() else {
        return no_store(internal_error());
    };
    let options = {
        let parameters: Vec<_> = ALGORITHMS
            .iter()
            .map(|alg| json!({"type":"public-key","alg":alg}))
            .collect();
        let excluded: Vec<_> = credentials
            .iter()
            .map(|entry| json!({"type":"public-key","id":entry.id}))
            .collect();
        json!({
            "challenge":URL_SAFE_NO_PAD.encode(challenge),
            "rp":{"name":"Jait","id":request.rp_id()},
            "user":{"id":user_handle,"name":user.username,"displayName":""},
            "pubKeyCredParams":parameters,"timeout":60000,"attestation":"none",
            "excludeCredentials":excluded,
            "authenticatorSelection":{"residentKey":"required","userVerification":"required","requireResidentKey":true},
            "extensions":{"credProps":true},"hints":[],
        })
    };
    request.cookies().begin(
        &state,
        Attempt::Registration(enrollment, challenge),
        options,
    )
}

pub(super) async fn register_verify(
    State(state): State<AuthState>,
    request: SignInRequest,
) -> Response {
    let user = match require_user(&state, &request.headers).await {
        Ok(user) => user,
        Err(error) => return no_store(*error),
    };
    let Some((attempt, cookie)) = request.cookies().consume(&state, Kind::Registration) else {
        return detail(400, "Start passkey enrollment again");
    };
    let result = match attempt {
        Some(Attempt::Registration(enrollment, challenge)) if enrollment.user_id == user.id => {
            finish_registration(&state, request, enrollment, challenge).await
        }
        _ => detail(400, "Start passkey enrollment again"),
    };
    with_cookie(result, cookie)
}

pub(super) async fn login_options(
    State(state): State<AuthState>,
    request: SignInRequest,
) -> Response {
    let Some(challenge) = challenge() else {
        return no_store(internal_error());
    };
    request.cookies().begin(&state, Attempt::PasskeyLogin(challenge),
        json!({"rpId":request.rp_id(),"challenge":URL_SAFE_NO_PAD.encode(challenge),"timeout":60000,"userVerification":"required"}))
}

pub(super) async fn login_verify(
    State(state): State<AuthState>,
    request: SignInRequest,
) -> Response {
    let Some((attempt, cookie)) = request.cookies().consume(&state, Kind::PasskeyLogin) else {
        return login_failed();
    };
    let result = if let Some(Attempt::PasskeyLogin(challenge)) = attempt {
        finish_login(&state, request, challenge).await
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
    request: SignInRequest,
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

async fn finish_login(state: &AuthState, request: SignInRequest, challenge: [u8; 32]) -> Response {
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
