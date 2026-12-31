//! Assistant profile requests through the real gateway executable and isolated storage.
use serde_json::{Value, json};
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use std::time::Duration;

const SECRET: &str = "isolated-binary-profile-test-secret";

impl Gateway {
    fn start() -> Self {
        Self::launch("assistant-profiles", SECRET, |_, _| {})
    }
}

#[tokio::test]
async fn assistant_profiles_are_persistent_and_owner_scoped() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |base: &str, path: &str| format!("{base}{path}");
    let collection = url(&gateway.base, "/api/assistants/profiles");
    for method in [reqwest::Method::GET, reqwest::Method::POST] {
        assert_eq!(
            client
                .request(method, &collection)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    let owner = client
        .post(url(&gateway.base, "/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let invitation = client
        .post(url(&gateway.base, "/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = client.post(url(&gateway.base, "/api/auth/register"))
        .json(&json!({"username":"other", "password":"other-pass-123", "invitation":invitation["invitation"]}))
        .send().await.unwrap().json::<Value>().await.unwrap();
    let other = other["access_token"].as_str().unwrap();
    let invalid = client
        .post(&collection)
        .bearer_auth(owner)
        .json(&json!({"name":"  "}))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    let created = client.post(&collection).bearer_auth(owner).json(&json!({
        "name":"  First  ", "description":"Original", "systemPrompt":"private fixture", "enabledSkills":["alpha", 7], "isDefault":false
    })).send().await.unwrap();
    assert_eq!(created.status(), 201);
    let created = created.json::<Value>().await.unwrap();
    let profile = &created["profile"];
    assert_eq!(profile["name"], "First");
    assert_eq!(profile["enabledSkills"], json!(["alpha"]));
    assert_eq!(profile["isDefault"], true);
    let id = profile["id"].as_str().unwrap();
    let item = format!("{collection}/{id}");
    for method in [
        reqwest::Method::GET,
        reqwest::Method::PATCH,
        reqwest::Method::DELETE,
    ] {
        assert_eq!(
            client
                .request(method.clone(), &item)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        let foreign = client
            .request(method.clone(), &item)
            .bearer_auth(other)
            .json(&json!({"name":"stolen"}))
            .send()
            .await
            .unwrap();
        assert_eq!(foreign.status(), 404);
        if method == reqwest::Method::GET {
            assert_missing_profile(foreign).await;
        }
    }
    let other_list = client
        .get(&collection)
        .bearer_auth(other)
        .send()
        .await
        .unwrap();
    assert_eq!(other_list.status(), 200);
    assert_eq!(other_list.headers()["cache-control"], "private, no-store");
    let other_list = other_list.json::<Value>().await.unwrap();
    assert_eq!(other_list["profiles"], json!([]));
    let updated = client
        .patch(&item)
        .bearer_auth(owner)
        .json(&json!({"description":"Updated", "runtimeMode":"supervised"}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    let updated = updated.json::<Value>().await.unwrap();
    assert_eq!(updated["profile"]["description"], "Updated");
    assert_eq!(updated["profile"]["runtimeMode"], "supervised");
    // A new default displaces the old one, and deleting it restores a default.
    let second = client
        .post(&collection)
        .bearer_auth(owner)
        .json(&json!({"name":"Second", "isDefault":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), 201);
    let second = second.json::<Value>().await.unwrap();
    assert_eq!(second["profile"]["isDefault"], true);
    let second_id = second["profile"]["id"].as_str().unwrap();
    let second_item = format!("{collection}/{second_id}");
    let first = client
        .get(&item)
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(first["profile"]["isDefault"], false);
    assert_eq!(
        client
            .delete(&second_item)
            .bearer_auth(other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let second = client
        .get(&second_item)
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(second["profile"]["isDefault"], true);
    assert_eq!(
        client
            .delete(&second_item)
            .bearer_auth(owner)
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    let first = client
        .get(&item)
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(first["profile"]["isDefault"], true);
    gateway.restart(SECRET);
    let collection = url(&gateway.base, "/api/assistants/profiles");
    let item = format!("{collection}/{id}");
    let fetched = client.get(&item).bearer_auth(owner).send().await.unwrap();
    assert_eq!(fetched.status(), 200);
    assert_eq!(fetched.headers()["cache-control"], "private, no-store");
    let fetched = fetched.json::<Value>().await.unwrap();
    assert_eq!(fetched["profile"]["description"], "Updated");
    let listed = client
        .get(&collection)
        .bearer_auth(owner)
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status(), 200);
    assert_eq!(listed.headers()["cache-control"], "private, no-store");
    let listed = listed.json::<Value>().await.unwrap();
    assert_eq!(listed["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(listed["profiles"][0]["systemPrompt"], "private fixture");
    assert_eq!(
        client
            .delete(&item)
            .bearer_auth(owner)
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    let deleted = client.get(&item).bearer_auth(owner).send().await.unwrap();
    assert_missing_profile(deleted).await;
}

async fn assert_missing_profile(response: reqwest::Response) {
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"NOT_FOUND","details":"Assistant profile not found"})
    );
}

#[tokio::test]
async fn failed_default_changes_roll_back() {
    let gateway = Gateway::start();
    let client = reqwest::Client::new();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let collection = format!("{}/api/assistants/profiles", gateway.base);
    let first = client
        .post(&collection)
        .bearer_auth(token)
        .json(&json!({"name":"First"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let first_id = first["profile"]["id"].as_str().unwrap();
    let second = client
        .post(&collection)
        .bearer_auth(token)
        .json(&json!({"name":"Second"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let second_id = second["profile"]["id"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_profile_insert BEFORE INSERT ON assistant_profiles WHEN NEW.name = 'Fail' BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
    let response = client
        .post(&collection)
        .bearer_auth(token)
        .json(&json!({"name":"Fail", "isDefault":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 500);
    let list = client
        .get(&collection)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        list["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == first_id && p["isDefault"] == true),
        "{list}"
    );
    db.execute_batch("DROP TRIGGER reject_profile_insert; CREATE TRIGGER reject_profile_default BEFORE UPDATE OF is_default ON assistant_profiles WHEN OLD.is_default = 0 AND NEW.is_default = 1 BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
    let response = client
        .patch(format!("{collection}/{second_id}"))
        .bearer_auth(token)
        .json(&json!({"isDefault":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 500);
    let list = client
        .get(&collection)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        list["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == first_id && p["isDefault"] == true),
        "{list}"
    );
    let response = client
        .delete(format!("{collection}/{first_id}"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 500);
    let list = client
        .get(&collection)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        list["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == first_id && p["isDefault"] == true),
        "{list}"
    );
}
