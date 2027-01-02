//! Plugin reads keep paths and configuration out of HTTP caches.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use reqwest::{Client, Method, header};
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn plugin_reads_are_private_and_head_never_scans() {
    let gateway = Gateway::launch(
        "plugin-reads",
        "isolated-plugin-read-fixture-only",
        |_, _| {},
    );
    let base = &gateway.base;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let user: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username": "owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = user["access_token"].as_str().unwrap();
    let plugins = format!("{base}/api/plugins");
    let manifest = |dir: &str, id: &str| {
        let path = gateway.directory.join(".jait/extensions").join(dir);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(
            path.join("jait.plugin.json"),
            json!({"id": id, "displayName":"Reader", "version":"1.0"}).to_string(),
        )
        .unwrap();
    };
    // Only metadata is present. No entry module or plugin runtime is needed.
    manifest("reader", "@demo/reader");
    let scanned = client
        .post(format!("{plugins}/scan"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(scanned.status(), 200);
    assert!(!scanned.headers().contains_key(header::CACHE_CONTROL));
    let mut list: Value = scanned.json().await.unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], "@demo/reader");
    assert_eq!(list[0]["status"], "installed");
    let config = json!({"mode": "sample"});
    let updated = client
        .patch(format!("{plugins}/%40demo%2Freader/config"))
        .bearer_auth(token)
        .json(&config)
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    assert!(!updated.headers().contains_key(header::CACHE_CONTROL));
    assert_eq!(updated.json::<Value>().await.unwrap(), config);
    list[0]["config"] = config.clone();
    // PATCH sets a new timestamp. Compare both GETs to the persisted record.
    let stamp: String = rusqlite::Connection::open_with_flags(
        gateway.directory.join("gateway.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap()
    .query_row(
        "SELECT updated_at FROM plugins WHERE id = ?1",
        ["@demo/reader"],
        |row| row.get(0),
    )
    .unwrap();
    list[0]["updatedAt"] = json!(stamp);

    // Reading the ID "scan" must not discover this second manifest.
    manifest("later", "later");
    for (suffix, expected) in [
        ("/scan", None),
        ("/gone", None),
        ("/gone/config", None),
        ("/%40demo%2Freader", Some(&list[0])),
        ("/%40demo%2Freader/config", Some(&config)),
        ("", Some(&list)),
    ] {
        for signed_in in [false, true] {
            for method in [Method::GET, Method::HEAD] {
                let mut request = client.request(method.clone(), format!("{plugins}{suffix}"));
                if signed_in {
                    request = request.bearer_auth(token);
                }
                let reply = request.send().await.unwrap();
                let status = match (signed_in, expected) {
                    (false, _) => 401,
                    (true, None) => 404,
                    (true, Some(_)) => 200,
                };
                assert_eq!(reply.status(), status, "{method} {suffix}");
                let policies = reply.headers().get_all(header::CACHE_CONTROL);
                let mut policies = policies.iter();
                assert_eq!(
                    policies.next().and_then(|value| value.to_str().ok()),
                    Some("private, no-store"),
                    "{method} {suffix}"
                );
                assert!(policies.next().is_none());
                if method == Method::HEAD {
                    assert!(reply.bytes().await.unwrap().is_empty());
                    continue;
                }
                let body = reply.json::<Value>().await.unwrap();
                match (signed_in, expected) {
                    (false, _) => assert_eq!(body, json!({"detail":"login_required"})),
                    (true, None) => assert_eq!(body, json!({"error":"Plugin not found"})),
                    (true, Some(value)) => assert_eq!(&body, value),
                }
            }
        }
    }
}
