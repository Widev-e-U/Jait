//! Exercise local and remote folder picker replies through the real HTTP router.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use reqwest::{Client, Method, header};
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn filesystem_browsing_and_errors_prevent_storage() {
    let gateway = Gateway::launch("folder-cache", "isolated-folder-cache-secret", |_, _| {});
    let base = &gateway.base;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let account = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let folder = gateway.directory.join("fixture");
    std::fs::create_dir_all(folder.join("A")).unwrap();
    std::fs::write(folder.join("item.txt"), "file data").unwrap();
    std::fs::write(folder.join(".hidden"), "omitted").unwrap();

    let check = |route: &str, path: Option<&std::path::Path>, signed_in: bool, status: u16| {
        let mut url = reqwest::Url::parse(&format!("{base}/api/filesystem/{route}")).unwrap();
        if let Some(path) = path {
            url.query_pairs_mut()
                .append_pair("path", path.to_str().unwrap());
        }
        let client = &client;
        async move {
            let mut payload = None;
            for method in [Method::GET, Method::HEAD] {
                let mut request = client.request(method.clone(), url.clone());
                if signed_in {
                    request = request.bearer_auth(token);
                }
                let response = request.send().await.unwrap();
                assert_eq!(response.status(), status, "{method} {url}");
                let values = response.headers().get_all(header::CACHE_CONTROL);
                let mut values = values.iter();
                assert_eq!(
                    values.next().and_then(|v| v.to_str().ok()),
                    Some("private, no-store"),
                    "{method} {url}"
                );
                assert!(
                    values.next().is_none(),
                    "duplicate policy on {method} {url}"
                );
                if method == Method::HEAD {
                    assert!(response.bytes().await.unwrap().is_empty());
                } else {
                    payload = Some(response.json::<Value>().await.unwrap());
                }
            }
            payload.unwrap()
        }
    };
    for route in ["nodes", "roots", "browse"] {
        let denial = check(route, None, false, 401).await;
        assert_eq!(denial["detail"], "login_required");
        assert!(
            !denial
                .to_string()
                .contains(gateway.directory.to_str().unwrap())
        );
    }

    let nodes = check("nodes", None, true, 200).await;
    assert_eq!(nodes["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(nodes["nodes"][0]["id"], "gateway");
    assert_eq!(nodes["nodes"][0]["isGateway"], true);
    let roots = check("roots?nodeId=gateway", None, true, 200).await;
    assert!(
        roots["roots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "Home" && entry["path"] == json!(gateway.directory))
    );
    let listing = check("browse", Some(&folder), true, 200).await;
    assert_eq!(listing["path"], json!(folder));
    assert_eq!(
        listing["entries"],
        json!([
            {"name":"A","type":"dir","path":folder.join("A")},
            {"name":"item.txt","type":"file","path":folder.join("item.txt")}
        ])
    );
    for (name, code) in [("absent", "BROWSE_FAILED"), ("item.txt", "NOT_A_DIRECTORY")] {
        let error = check("browse", Some(&folder.join(name)), true, 400).await;
        assert_eq!(error["error"], code);
    }
    for route in ["roots?nodeId=offline", "browse?nodeId=offline"] {
        let error = check(route, None, true, 502).await;
        assert_eq!(error["error"], "NODE_BROWSE_FAILED");
        assert!(error.get("entries").is_none() && error.get("roots").is_none());
    }
}
