//! Signed-in readers and a signed-out control for isolated HTTP privacy tests.
use reqwest::{Client, Method, header::CACHE_CONTROL};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) struct Readers {
    pub client: Client,
    pub owner: String,
    pub other: String,
    base: String,
}

impl Readers {
    pub async fn register(base: &str) -> Self {
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let post = |path: &str, token: &str, body: Value| {
            let mut request = client.post(format!("{base}{path}")).json(&body);
            if !token.is_empty() {
                request = request.bearer_auth(token);
            }
            async move {
                request
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap()
            }
        };
        let register = "/api/auth/register";
        let auth = post(
            register,
            "",
            json!({"username":"owner","password":"owner-pass-123"}),
        )
        .await;
        let owner = auth["access_token"].as_str().unwrap().to_owned();
        let invite = post("/api/auth/invitations", &owner, json!({})).await;
        let second = post(
            register,
            "",
            json!({"username":"other","password":"other-pass-123","invitation":invite["invitation"]}),
        )
        .await;
        let other = second["access_token"].as_str().unwrap().to_owned();
        Self {
            base: base.to_owned(),
            client,
            owner,
            other,
        }
    }

    /// Check both ways to read the same resource and return the GET body.
    pub async fn read(&self, path: &str, token: &str, expected: u16) -> Value {
        let mut body = None;
        for method in [Method::GET, Method::HEAD] {
            let mut request = self
                .client
                .request(method.clone(), format!("{}{path}", self.base));
            if !token.is_empty() {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), expected, "{method} {path}");
            let policies = response
                .headers()
                .get_all(CACHE_CONTROL)
                .iter()
                .collect::<Vec<_>>();
            assert_eq!(
                policies,
                ["private, no-store"],
                "{method} {path} ({expected})"
            );
            if method == Method::HEAD {
                assert!(
                    response.bytes().await.unwrap().is_empty(),
                    "{method} {path}"
                );
            } else {
                body = Some(response.json().await.unwrap());
            }
        }
        body.unwrap()
    }
}
