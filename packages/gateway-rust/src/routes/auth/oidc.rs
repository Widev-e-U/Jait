//! Gateway sign-in through a single explicitly configured OpenID Connect issuer.
use crate::security::ssrf_guard::SsrfGuard;
use serde_json::{Value, json};
use url::Url;

#[derive(Clone)]
pub struct OidcSettings {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub label: Option<String>,
    pub endpoint_hosts: Vec<String>,
    pub allowed_group: Option<String>,
    pub auto_provision: bool,
}

impl OidcSettings {
    pub(crate) fn from_lookup(lookup: &impl Fn(&str) -> Option<String>) -> Option<Self> {
        let read = |key| {
            lookup(key)
                .map(|value| crate::text::js_trim(&value).to_owned())
                .filter(|value| !value.is_empty())
        };
        Some(Self {
            issuer: read("JAIT_OIDC_ISSUER")?,
            client_id: read("JAIT_OIDC_CLIENT_ID")?,
            client_secret: read("JAIT_OIDC_CLIENT_SECRET")?,
            label: read("JAIT_OIDC_LABEL"),
            allowed_group: read("JAIT_OIDC_ALLOWED_GROUP"),
            auto_provision: read("JAIT_OIDC_AUTO_PROVISION").as_deref() == Some("true"),
            endpoint_hosts: read("JAIT_OIDC_ENDPOINT_HOSTS")
                .unwrap_or_default()
                .split(',')
                .map(crate::text::js_trim)
                .filter(|host| !host.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        let invalid =
            "JAIT_OIDC_ISSUER must be an allowed HTTPS URL without credentials, query or fragment";
        let issuer = SsrfGuard::default()
            .validate(&self.issuer)
            .map_err(|_| invalid)?;
        if issuer.scheme() != "https"
            || !issuer.username().is_empty()
            || issuer.password().is_some()
            || issuer.query().is_some()
            || issuer.fragment().is_some()
        {
            return Err(invalid);
        }
        if self.client_id.is_empty() || self.client_secret.is_empty() {
            return Err("OIDC requires a client ID and secret");
        }
        if self.auto_provision && self.allowed_group.is_none() {
            return Err("JAIT_OIDC_AUTO_PROVISION requires JAIT_OIDC_ALLOWED_GROUP");
        }
        Ok(())
    }

    pub(super) fn appearance(&self) -> Value {
        let issuer = Url::parse(&self.issuer).expect("validated issuer");
        let host = issuer.host_str().expect("HTTPS issuer has a host");
        let brand = BRANDS
            .iter()
            .find(|brand| {
                brand.hosts.iter().any(|pattern| {
                    if pattern.starts_with('.') {
                        host.ends_with(pattern)
                    } else {
                        host == *pattern
                    }
                })
            })
            .or_else(|| {
                let label = self.label.as_deref()?;
                BRANDS.iter().find(|brand| {
                    label.eq_ignore_ascii_case(brand.label)
                        || brand
                            .aliases
                            .iter()
                            .any(|alias| label.eq_ignore_ascii_case(alias))
                })
            });
        json!({
            "label": self.label.as_deref().or(brand.map(|brand| brand.label)).unwrap_or("Single sign-on"),
            "icon": brand.map(|brand| brand.icon),
        })
    }
}

struct Brand {
    icon: &'static str,
    label: &'static str,
    hosts: &'static [&'static str],
    aliases: &'static [&'static str],
}

const BRANDS: &[Brand] = &[
    Brand {
        icon: "google",
        label: "Google",
        hosts: &["accounts.google.com"],
        aliases: &[],
    },
    Brand {
        icon: "microsoft",
        label: "Microsoft",
        hosts: &[
            "login.microsoftonline.com",
            "login.microsoftonline.us",
            "login.live.com",
            ".b2clogin.com",
        ],
        aliases: &["microsoft entra id", "entra id", "azure ad"],
    },
    Brand {
        icon: "github",
        label: "GitHub",
        hosts: &["github.com"],
        aliases: &[],
    },
    Brand {
        icon: "gitlab",
        label: "GitLab",
        hosts: &["gitlab.com"],
        aliases: &[],
    },
    Brand {
        icon: "apple",
        label: "Apple",
        hosts: &["appleid.apple.com"],
        aliases: &[],
    },
    Brand {
        icon: "okta",
        label: "Okta",
        hosts: &[".okta.com", ".okta-emea.com", ".oktapreview.com"],
        aliases: &[],
    },
    Brand {
        icon: "auth0",
        label: "Auth0",
        hosts: &[".auth0.com"],
        aliases: &[],
    },
];

mod provider;
pub(super) use provider::Provider;

use super::{
    AuthState, database_failure, internal_error, no_store, reauthenticate,
    sign_in::{self, AttemptCookies, Kind, SignInRequest, detail, with_cookie},
    token_response,
};
use crate::{security::http_auth::AuthUser, services::users::UserService};
use axum::{
    Extension,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

const CALLBACK_PATH: &str = "/api/auth/oidc/callback";

pub(super) struct Attempt {
    state: String,
    nonce: String,
    verifier: String,
    link: Option<Link>,
}

struct Link {
    user_id: String,
    verified_hash: String,
}

pub(super) async fn start(State(state): State<AuthState>, request: SignInRequest) -> Response {
    begin(&state, request, None).await
}

pub(super) async fn link(
    State(state): State<AuthState>,
    Extension(user): Extension<AuthUser>,
    request: SignInRequest,
) -> Response {
    let link = match verified_link(&state, user, &request).await {
        Ok(link) => link,
        Err(error) => return no_store(*error),
    };
    begin(&state, request, Some(link)).await
}

async fn verified_link(
    state: &AuthState,
    user: AuthUser,
    request: &SignInRequest,
) -> Result<Link, Box<Response>> {
    let verified_hash = reauthenticate(state, &user, &request.body).await?;
    Ok(Link {
        user_id: user.id,
        verified_hash,
    })
}

async fn begin(state: &AuthState, request: SignInRequest, link: Option<Link>) -> Response {
    let Some(provider) = state.oidc.as_ref() else {
        return no_store(internal_error());
    };
    let mut random = [0; 96];
    if getrandom::fill(&mut random).is_err() {
        return no_store(internal_error());
    }
    let attempt = Attempt {
        state: URL_SAFE_NO_PAD.encode(&random[..32]),
        nonce: URL_SAFE_NO_PAD.encode(&random[32..64]),
        verifier: URL_SAFE_NO_PAD.encode(&random[64..]),
        link,
    };
    let redirect = request
        .origin
        .join(CALLBACK_PATH)
        .expect("fixed callback path");
    let url = match provider
        .authorization_url(
            redirect.as_str(),
            &attempt.state,
            &attempt.nonce,
            &attempt.verifier,
        )
        .await
    {
        Ok(url) => url,
        Err(_) => return detail(502, "The sign-in provider is unavailable"),
    };
    request.cookies().begin(
        state,
        sign_in::Attempt::Oidc(attempt),
        json!({"url": url.as_str()}),
    )
}

pub(super) async fn unlink(
    State(state): State<AuthState>,
    Extension(user): Extension<AuthUser>,
    request: SignInRequest,
) -> Response {
    let link = match verified_link(&state, user, &request).await {
        Ok(link) => link,
        Err(error) => return no_store(*error),
    };
    let Some(provider) = state.oidc.clone() else {
        return no_store(internal_error());
    };
    let consumed = request.cookies().consume(&state, Kind::Oidc);
    let result = match state
        .with_database(move |db| {
            Ok(UserService::new(db).unlink_oidc_user(
                &provider.settings.issuer,
                &link.user_id,
                &link.verified_hash,
            )?)
        })
        .await
    {
        Ok(true) => no_store(StatusCode::NO_CONTENT.into_response()),
        Ok(false) => detail(403, "Incorrect password"),
        Err(error) => no_store(database_failure(&error)),
    };
    if let Some((_, cookie)) = consumed {
        return with_cookie(result, cookie);
    }
    result
}

pub(super) async fn callback(
    State(state): State<AuthState>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let Some(origin) = state.auth_origin.as_deref() else {
        return callback_redirect("/?sign-in=failed");
    };
    let cookies = AttemptCookies::new(&headers, origin.starts_with("https://"));
    let Some((attempt, cookie)) = cookies.consume(&state, Kind::Oidc) else {
        return callback_redirect("/?sign-in=failed");
    };
    let result = match attempt {
        Some(sign_in::Attempt::Oidc(attempt)) => {
            finish_callback(&state, &headers, origin, uri.query().unwrap_or(""), attempt).await
        }
        _ => callback_redirect("/?sign-in=failed"),
    };
    with_cookie(result, cookie)
}

async fn finish_callback(
    state: &AuthState,
    headers: &HeaderMap,
    origin: &str,
    query: &str,
    attempt: Attempt,
) -> Response {
    let failure = if attempt.link.is_some() {
        "/settings?tab=general&sign-in=failed"
    } else {
        "/?sign-in=failed"
    };
    let Some(provider) = state.oidc.clone() else {
        return callback_redirect(failure);
    };
    if let Some(link) = &attempt.link
        && state
            .resolve_user(headers)
            .is_none_or(|user| user.id != link.user_id)
    {
        return callback_redirect(failure);
    }
    let redirect = format!("{origin}{CALLBACK_PATH}");
    let Ok(identity) = provider
        .verified_identity(
            query,
            &redirect,
            &attempt.state,
            &attempt.nonce,
            &attempt.verifier,
        )
        .await
    else {
        return callback_redirect(failure);
    };
    if let Some(link) = attempt.link {
        let linked = state
            .with_database(move |db| {
                Ok(UserService::new(db).link_oidc_user(
                    &provider.settings.issuer,
                    &identity.subject,
                    &link.user_id,
                    &link.verified_hash,
                )?)
            })
            .await;
        return if matches!(linked, Ok(true)) {
            callback_redirect("/settings?tab=general&sign-in=linked")
        } else {
            callback_redirect(failure)
        };
    }
    let user = match state
        .with_database(move |db| {
            let users = UserService::new(db);
            let issuer = &provider.settings.issuer;
            if provider.settings.auto_provision && provider.settings.allowed_group.is_some() {
                users.provision_oidc_user(
                    issuer,
                    &identity.subject,
                    identity.preferred_username.as_deref(),
                )
            } else {
                Ok(users.find_oidc_user(issuer, &identity.subject)?)
            }
        })
        .await
    {
        Ok(Some(user)) => user,
        Ok(None) => return callback_redirect("/?sign-in=unlinked"),
        Err(_) => return callback_redirect(failure),
    };
    let Ok(session) = token_response(
        AuthUser {
            id: user.id,
            username: user.username,
        },
        state,
    ) else {
        return callback_redirect(failure);
    };
    let cookie = session.headers()[header::SET_COOKIE].clone();
    with_cookie(callback_redirect("/"), cookie)
}

fn callback_redirect(location: &'static str) -> Response {
    let mut response = no_store(Redirect::to(location).into_response());
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

#[cfg(test)]
mod tests;
