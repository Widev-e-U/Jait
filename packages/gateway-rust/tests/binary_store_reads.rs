//! Store reads through the isolated binary. The local catalog cannot provide downloads.
#[path = "support/fixture.rs"]
mod fixture;

use axum::{
    Json, Router,
    http::{Method, StatusCode, Uri},
};
use fixture::Gateway;
use reqwest::{Client, RequestBuilder, header::CACHE_CONTROL};
use serde_json::{Value, json};
use std::{
    fs,
    sync::{Arc, Mutex},
    time::Duration,
};

const LOCAL: &str = "---\nname: local-example\ndescription: Fixture skill\n---\nLocal contents\n";
const SEARCH: &str = "/api/v1/search?q=topic&limit=25";
const SKILL: &str = "/api/v1/skills/local-example";
const PACKAGES: &str = "/api/v1/plugins?limit=50";
const MISSING: &str = "/api/v1/skills/missing";

fn catalog(path: &str) -> (StatusCode, Json<Value>) {
    let body = match path {
        SEARCH => json!({
            "results": [{"slug":"local-example","displayName":"Example","installed":false}]
        }),
        SKILL => json!({
            "skill":{"slug":"local-example","stats":{"downloads":11,"stars":3}},
            "latestVersion":{"version":"1.2.3"},
            "installed":false
        }),
        PACKAGES => json!({"items":[{"name":"demo","version":"0.1.0"}]}),
        _ => return (StatusCode::NOT_FOUND, Json(json!({"error":"Not found"}))),
    };
    (StatusCode::OK, Json(body))
}

async fn check(request: RequestBuilder, status: u16, expected: Option<&Value>) {
    let reply = request.send().await.unwrap();
    assert_eq!(reply.status(), status, "{}", reply.url());
    let policies = reply.headers().get_all(CACHE_CONTROL);
    let mut values = policies.iter();
    assert_eq!(
        values.next().map(|value| value.as_bytes()),
        Some(&b"private, no-store"[..]),
        "{}",
        reply.url()
    );
    assert!(values.next().is_none());
    let bytes = reply.bytes().await.unwrap();
    match expected {
        Some(body) => assert_eq!(&serde_json::from_slice::<Value>(&bytes).unwrap(), body),
        None => assert!(bytes.is_empty()),
    }
}

#[tokio::test]
async fn store_catalog_headers_read_details_without_downloading_or_changing_skills() {
    let reads = Arc::new(Mutex::new(Vec::new()));
    let log = reads.clone();
    let app = Router::new().fallback(move |method: Method, uri: Uri| {
        let log = log.clone();
        async move {
            let path = uri.path_and_query().unwrap().as_str();
            log.lock().unwrap().push((method, path.to_owned()));
            catalog(path)
        }
    });
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", socket.local_addr().unwrap());
    let registry = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    let gateway = Gateway::launch("store-reads", "isolated-catalog-reads", |dir, cmd| {
        let local = dir.join(".jait/skills/local-example");
        fs::create_dir_all(&local).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&local, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(local.join("SKILL.md"), LOCAL).unwrap();
        cmd.env("CLAWHUB_REGISTRY", url);
    });
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner","password":"catalog-owner-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let base = format!("{}/api/store", gateway.base);
    // The local skill is installed even though the catalog reports otherwise.
    let detail = json!({"skill":{"slug":"local-example","stats":{"downloads":11,"stars":3}},
                        "latestVersion":{"version":"1.2.3"},"installed":true});
    let results = json!({"results":[{"slug":"local-example","displayName":"Example","installed":true,
                        "stats":{"downloads":11,"stars":3},"latestVersion":{"version":"1.2.3"}}]});
    let packages = json!({"items":[{"name":"demo","version":"0.1.0"}]});
    let missing = json!({"statusCode":500,"error":"Internal Server Error",
                         "message":"ClawHub API error: 404 Not Found (/api/v1/skills/missing)"});
    let denial = json!({"detail":"login_required"});
    let mut expected = Vec::new();
    for (suffix, status, body, paths) in [
        (
            "skills?q=topic&limit=25",
            200,
            &results,
            &[SEARCH, SKILL][..],
        ),
        ("skills/local-example", 200, &detail, &[SKILL][..]),
        ("packages?limit=50", 200, &packages, &[PACKAGES][..]),
        ("skills/missing", 500, &missing, &[MISSING][..]),
    ] {
        for signed in [false, true] {
            for method in [Method::GET, Method::HEAD] {
                let mut req = client.request(method.clone(), format!("{base}/{suffix}"));
                let (code, payload) = if signed {
                    req = req.bearer_auth(token);
                    expected.extend(paths.iter().map(|p| (Method::GET, (*p).to_owned())));
                    (status, body)
                } else {
                    (401, &denial)
                };
                check(req, code, (method == Method::GET).then_some(payload)).await;
                assert_eq!(*reads.lock().unwrap(), expected);
            }
        }
    }
    check(
        client
            .head(format!("{base}/skills/local-example"))
            .bearer_auth(token)
            .json(&json!({"version":"9.9.9"})),
        200,
        None,
    )
    .await;
    expected.push((Method::GET, SKILL.to_owned()));
    assert_eq!(*reads.lock().unwrap(), expected);
    let root = gateway.directory.join(".jait/skills");
    let local = root.join("local-example");
    assert_eq!(fs::read_to_string(local.join("SKILL.md")).unwrap(), LOCAL);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    assert_eq!(fs::read_dir(local).unwrap().count(), 1);
    registry.abort();
}
