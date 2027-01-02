//! Exercise the public project router, including failures before file dispatch.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use reqwest::{Client, RequestBuilder, Response, header};
use serde_json::{Value, json};
use std::time::Duration;

async fn json_response(request: RequestBuilder, status: u16) -> Value {
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), status, "{}", response.url());
    response.json().await.unwrap()
}

async fn checked(request: RequestBuilder, status: u16, policy: &str) -> Response {
    let response = request.send().await.unwrap();
    let url = response.url();
    assert_eq!(response.status(), status, "{url}");
    let values = response.headers().get_all(header::CACHE_CONTROL);
    let mut values = values.iter();
    assert_eq!(
        values.next().and_then(|v| v.to_str().ok()),
        Some(policy),
        "{url}"
    );
    assert!(values.next().is_none(), "multiple cache policies for {url}");
    response
}

#[tokio::test]
async fn project_file_reads_and_denials_prevent_storage() {
    const PRIVATE: &str = "private, no-store";
    let gateway = Gateway::launch("project-cache", "isolated-project-cache-secret", |_, _| {});
    let base = &gateway.base;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = |body: Value| {
        json_response(
            client.post(format!("{base}/api/auth/register")).json(&body),
            200,
        )
    };
    let account = register(json!({"username":"owner","password":"owner-pass-123"})).await;
    let owner = account["access_token"].as_str().unwrap();
    let invitation = json_response(
        client
            .post(format!("{base}/api/auth/invitations"))
            .bearer_auth(owner)
            .json(&json!({})),
        200,
    )
    .await;
    let other_account = register(json!({
        "username":"other","password":"other-pass-123","invitation":invitation["invitation"]
    }))
    .await;
    let other = other_account["access_token"].as_str().unwrap();

    let root = gateway.directory.join("work");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("note.txt"), "original").unwrap();
    let project = json_response(
        client
            .post(format!("{base}/api/projects"))
            .bearer_auth(owner)
            .json(&json!({"title":"Private files","rootPath":root})),
        201,
    )
    .await;
    let id = project["id"].as_str().unwrap();
    let write = client
        .post(format!("{base}/api/project/write"))
        .bearer_auth(owner)
        .json(&json!({"projectId":id,"path":"note.txt","content":"private needle"}))
        .send()
        .await
        .unwrap();
    assert_eq!(write.status(), 200);
    assert!(!write.headers().contains_key(header::CACHE_CONTROL));
    assert_eq!(
        std::fs::read_to_string(root.join("note.txt")).unwrap(),
        "private needle"
    );

    for (route, query) in [
        ("info", ""),
        ("list", ""),
        ("read", "&path=note.txt"),
        ("stat", "&path=note.txt"),
        ("backup", "&path=note.txt"),
        ("search", "&mode=content&query=needle"),
        ("download", "&path=note.txt"),
    ] {
        let url = format!("{base}/api/project/{route}?projectId={id}{query}");
        let denied = checked(client.get(&url).bearer_auth(other), 404, PRIVATE).await;
        let denied = denied.text().await.unwrap();
        assert!(!denied.contains("private needle") && !denied.contains("original"));
        assert!(!denied.contains(root.to_str().unwrap()));
        let anonymous = checked(client.get(&url), 401, PRIVATE).await;
        assert_eq!(
            anonymous.json::<Value>().await.unwrap()["detail"],
            "login_required"
        );

        // This router has explicit GET handlers. HEAD must not trigger a new file read.
        for (request, status) in [
            (client.head(&url), 401),
            (client.head(&url).bearer_auth(owner), 405),
        ] {
            let head = checked(request, status, PRIVATE).await;
            assert!(head.bytes().await.unwrap().is_empty());
        }

        let request = client.get(&url).bearer_auth(owner);
        if route == "download" {
            let response = checked(request, 200, "no-store").await;
            assert!(
                response.headers()[header::CONTENT_DISPOSITION]
                    .to_str()
                    .unwrap()
                    .starts_with("attachment;")
            );
            assert_eq!(response.headers()["x-content-type-options"], "nosniff");
            assert_eq!(response.bytes().await.unwrap().as_ref(), b"private needle");
            continue;
        }
        let body = checked(request, 200, PRIVATE)
            .await
            .json::<Value>()
            .await
            .unwrap();
        match route {
            "info" => assert_eq!(body["root"], json!(root)),
            "list" => assert_eq!(body["entries"], json!(["note.txt"])),
            "read" => assert_eq!(body["content"], "private needle"),
            "stat" => assert_eq!(body["size"], 14),
            "backup" => {
                assert_eq!(body["originalContent"], "original");
                assert_eq!(body["currentContent"], "private needle");
            }
            "search" => {
                assert_eq!(body["matches"][0]["file"], "note.txt");
                assert_eq!(body["matches"][0]["content"], "private needle");
            }
            _ => unreachable!(),
        }
    }

    for (route, status) in [("read", 400), ("download", 403)] {
        let url = format!("{base}/api/project/{route}?projectId={id}&path=../outside");
        checked(client.get(url).bearer_auth(owner), status, PRIVATE).await;
    }
}
