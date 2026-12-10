//! Shared origin, body limit, and single-use attempt cookies for sign-in methods.
use super::{
    AuthState, internal_error, no_store, oidc, parse_body_with_limit, passkeys, response,
    sign_in_origin_matches,
};
use axum::{
    extract::{FromRequest, Request},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const ATTEMPT_SECONDS: u64 = 300;
const MAX_ATTEMPTS: usize = 2048;

#[derive(Clone, Default)]
pub(super) struct Attempts(Arc<Mutex<HashMap<String, PendingAttempt>>>);

struct PendingAttempt {
    expires: Instant,
    attempt: Attempt,
}

pub(super) enum Attempt {
    Registration(passkeys::Enrollment, [u8; 32]),
    PasskeyLogin([u8; 32]),
    Oidc(oidc::Attempt),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Registration,
    PasskeyLogin,
    Oidc,
}

impl Attempt {
    fn kind(&self) -> Kind {
        match self {
            Self::Registration(..) => Kind::Registration,
            Self::PasskeyLogin(_) => Kind::PasskeyLogin,
            Self::Oidc(_) => Kind::Oidc,
        }
    }
}

pub(super) struct SignInRequest {
    pub(super) origin: url::Url,
    pub(super) headers: HeaderMap,
    pub(super) body: Value,
}

pub(super) struct SignInRejection(Box<Response>);

impl IntoResponse for SignInRejection {
    fn into_response(self) -> Response {
        *self.0
    }
}

impl FromRequest<AuthState> for SignInRequest {
    type Rejection = SignInRejection;

    async fn from_request(request: Request, state: &AuthState) -> Result<Self, Self::Rejection> {
        let (parts, body) = request.into_parts();
        if !sign_in_origin_matches(state, &parts.headers) {
            return Err(SignInRejection(Box::new(detail(
                403,
                "Invalid sign-in origin",
            ))));
        }
        let origin = state
            .auth_origin
            .as_deref()
            .and_then(|origin| url::Url::parse(origin).ok())
            .ok_or_else(|| SignInRejection(Box::new(no_store(internal_error()))))?;
        let body = parse_body_with_limit(body, &parts.headers, 64 * 1024)
            .await
            .map_err(|error| SignInRejection(Box::new(no_store(*error))))?;
        Ok(Self {
            origin,
            headers: parts.headers,
            body,
        })
    }
}

pub(super) struct AttemptCookies<'a> {
    headers: &'a HeaderMap,
    secure: bool,
}

impl<'a> AttemptCookies<'a> {
    pub(super) fn new(headers: &'a HeaderMap, secure: bool) -> Self {
        Self { headers, secure }
    }

    fn name(&self, kind: Kind) -> &'static str {
        match (self.secure, kind) {
            (true, Kind::Registration) => "__Host-jait_auth_registration",
            (true, Kind::PasskeyLogin) => "__Host-jait_auth_passkey",
            (true, Kind::Oidc) => "__Host-jait_auth_oidc",
            (false, Kind::Registration) => "jait_auth_registration",
            (false, Kind::PasskeyLogin) => "jait_auth_passkey",
            (false, Kind::Oidc) => "jait_auth_oidc",
        }
    }

    fn attempt_id(&self, kind: Kind) -> Option<&str> {
        let name = self.name(kind);
        self.headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok())
            .flat_map(|header| header.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    }

    fn cookie(&self, kind: Kind, id: &str, max_age: u64) -> HeaderValue {
        let name = self.name(kind);
        let secure = if self.secure { "; Secure" } else { "" };
        format!("{name}={id}; Max-Age={max_age}; Path=/; HttpOnly; SameSite=Lax{secure}")
            .parse()
            .expect("constant cookie attributes and base64url ID")
    }

    pub(super) fn begin(&self, state: &AuthState, attempt: Attempt, body: Value) -> Response {
        let mut id = [0; 32];
        if getrandom::fill(&mut id).is_err() {
            return no_store(internal_error());
        }
        let id = URL_SAFE_NO_PAD.encode(id);
        let kind = attempt.kind();
        let now = Instant::now();
        let mut attempts = state
            .sign_in_attempts
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(previous) = self.attempt_id(kind)
            && attempts
                .get(previous)
                .is_some_and(|entry| entry.attempt.kind() == kind)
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
                attempt,
            },
        );
        with_cookie(
            no_store(response(200, body)),
            self.cookie(kind, &id, ATTEMPT_SECONDS),
        )
    }

    pub(super) fn consume(
        &self,
        state: &AuthState,
        kind: Kind,
    ) -> Option<(Option<Attempt>, HeaderValue)> {
        let id = self.attempt_id(kind)?;
        let mut attempts = state
            .sign_in_attempts
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if attempts.get(id)?.attempt.kind() != kind {
            return None;
        }
        let entry = attempts.remove(id).expect("entry under the same lock");
        Some((
            (entry.expires > Instant::now()).then_some(entry.attempt),
            self.cookie(kind, "", 0),
        ))
    }
}

impl SignInRequest {
    pub(super) fn cookies(&self) -> AttemptCookies<'_> {
        AttemptCookies::new(&self.headers, self.origin.scheme() == "https")
    }
}

pub(super) fn detail(status: u16, text: &str) -> Response {
    no_store(response(status, json!({"detail":text})))
}

pub(super) fn with_cookie(mut result: Response, cookie: HeaderValue) -> Response {
    result.headers_mut().append(header::SET_COOKIE, cookie);
    result
}
