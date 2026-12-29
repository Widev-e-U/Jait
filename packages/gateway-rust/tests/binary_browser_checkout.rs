//! Exercise the browser benchmark's checkout subset through the native preview proxy.
use std::{path::PathBuf, time::Duration};

use axum::{
    Router,
    body::Bytes,
    extract::DefaultBodyLimit,
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use jait_gateway::{
    config::GatewayConfig,
    runtime::application::{Application, ApplicationConfig},
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::oneshot};

const SHIPPING_FORM: &str = r#"<!doctype html><html lang="en"><title>Shipping</title>
<form id="shipping-form" method="post" action="/checkout/shipping">
<label>Full name <input name="fullName"></label>
<label><input name="terms" type="checkbox" value="yes"> Accept terms</label>
<button>Continue</button>
</form></html>"#;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("browser-checkout-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn submit_shipping(body: Bytes) -> Response {
    let mut name = None;
    let mut terms = None;
    for (field, value) in url::form_urlencoded::parse(&body) {
        match field.as_ref() {
            "fullName" => {
                name.get_or_insert(value);
            }
            "terms" => {
                terms.get_or_insert(value);
            }
            _ => {}
        }
    }
    if name.is_some_and(|name| !name.trim().is_empty()) && terms.as_deref() == Some("yes") {
        Redirect::to("/checkout/payment").into_response()
    } else {
        (StatusCode::UNPROCESSABLE_ENTITY, Html(SHIPPING_FORM)).into_response()
    }
}

fn checkout_fixture() -> Router {
    Router::new()
        .route(
            "/checkout",
            get(|| async {
                (
                    StatusCode::FOUND,
                    [("location", "/auth/session-check?next=/checkout/start")],
                )
            }),
        )
        .route(
            "/auth/session-check",
            get(|| async { (StatusCode::FOUND, [("location", "/checkout/start")]) }),
        )
        .route(
            "/checkout/shipping",
            get(|| async { Html(SHIPPING_FORM) }).post(submit_shipping),
        )
        .layer(DefaultBodyLimit::max(16 * 1024))
}

async fn register(
    client: &reqwest::Client,
    base: &str,
    username: &str,
    invitation: Option<&str>,
) -> (String, String) {
    let mut body = json!({"username": username, "password": "fixture-password-123"});
    if let Some(code) = invitation {
        body["invitation"] = json!(code);
    }
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "register {username}");
    let user: Value = response.json().await.unwrap();
    (
        user["user"]["id"].as_str().unwrap().to_owned(),
        user["access_token"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test]
async fn native_preview_checkout_preserves_redirects_and_rejects_blank_shipping_names() {
    let root = Scratch::new();
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = upstream.local_addr().unwrap().port();
    let (stop_fixture, fixture_stopped) = oneshot::channel::<()>();
    let fixture = tokio::spawn(async move {
        axum::serve(upstream, checkout_fixture())
            .with_graceful_shutdown(async {
                let _ = fixture_stopped.await;
            })
            .await
            .unwrap();
    });
    let app = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        ApplicationConfig {
            database_path: root.0.join("gateway.sqlite"),
            project_root: root.0.clone(),
            jwt_secret: "test-browser-checkout-preview".into(),
            cors_origin: String::new(),
            auth_origin: None,
            auth_oidc: None,
            web_root: None,
            health: None,
        },
    )
    .await
    .unwrap();
    let ports = app.preview_ports();
    let base = format!("http://{}", app.local_addr().unwrap());
    let prefix = format!("{base}/api/dev-proxy/{port}");
    let checkout = format!("{prefix}/checkout");
    let (stop_gateway, gateway_stopped) = oneshot::channel::<()>();
    let gateway = tokio::spawn(async move {
        app.serve(async {
            let _ = gateway_stopped.await;
        })
        .await
        .unwrap();
    });
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, access) = register(&client, &base, "checkout-owner", None).await;
    let invitation: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&access)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let code = invitation["invitation"].as_str().unwrap();
    let (_, other_access) = register(&client, &base, "checkout-other", Some(code)).await;
    ports.register(&owner, port);

    let anonymous = client.get(&checkout).send().await.unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let other = client
        .get(&checkout)
        .bearer_auth(other_access)
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::FORBIDDEN);

    let first = client
        .get(&checkout)
        .bearer_auth(&access)
        .send()
        .await
        .unwrap();
    let first_location = format!("/api/dev-proxy/{port}/auth/session-check?next=/checkout/start");
    assert_eq!(first.status(), StatusCode::FOUND);
    assert_eq!(first.headers()["location"], first_location);
    let second = client
        .get(format!("{base}{first_location}"))
        .bearer_auth(&access)
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::FOUND);
    assert_eq!(
        second.headers()["location"],
        format!("/api/dev-proxy/{port}/checkout/start")
    );

    let shipping = format!("{prefix}/checkout/shipping");
    let submit = |body: &str| {
        client
            .post(&shipping)
            .bearer_auth(&access)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body.to_owned())
            .send()
    };
    let valid = submit("fullName=Ada+Lovelace&terms=yes").await.unwrap();
    assert_eq!(valid.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        valid.headers()["location"],
        format!("/api/dev-proxy/{port}/checkout/payment")
    );
    for body in ["fullName=+++&terms=yes", "fullName=Ada+Lovelace"] {
        let invalid = submit(body).await.unwrap();
        assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(invalid.headers().get("location").is_none());
        let form = invalid.text().await.unwrap();
        assert!(form.contains(r#"id="shipping-form""#));
        assert!(form.contains(&format!(
            r#"action="/api/dev-proxy/{port}/checkout/shipping""#
        )));
    }

    let oversized = format!("fullName={}&terms=yes", "a".repeat(16 * 1024));
    let refused = submit(&oversized).await.unwrap();
    assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(refused.headers().get("location").is_none());

    stop_gateway.send(()).unwrap();
    stop_fixture.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        gateway.await.unwrap();
        fixture.await.unwrap();
    })
    .await
    .unwrap();
}
