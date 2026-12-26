//! Settings need the exact owner bearer/session or a signed deferred
//! reference from the still-running child. Approval remains per mutation.
use super::*;

pub(super) async fn check(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    session: &str,
    refs: &[Value],
) {
    const HEADER: &str = "x-jait-settings-access";
    let server = refs.iter().find(|r| r["name"] == "jait").unwrap();
    let endpoint = server["url"].as_str().unwrap();
    let headers = server["headers"].as_array().unwrap();
    let authorization = headers
        .iter()
        .find(|h| h["name"] == "Authorization")
        .unwrap()["value"]
        .as_str()
        .unwrap();
    let proof = headers.iter().find(|h| h["name"] == HEADER).unwrap()["value"]
        .as_str()
        .unwrap();
    assert_eq!(proof.len(), 64);
    assert!(
        refs.iter().find(|r| r["name"] == "jait_core").unwrap()["headers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["name"] != HEADER)
    );
    let request = |name: &str, args: Value| json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":name,"arguments":args}});
    let read = request("settings_get", json!({}));
    let acp = || client.post(endpoint).header("Authorization", authorization);
    let account = || client.post(endpoint).bearer_auth(token);
    for denied in [
        acp(),
        acp().header(HEADER, "0".repeat(64)),
        acp().header(HEADER, proof).header(HEADER, proof),
        client
            .post(format!("{endpoint}&runtimeMode=full-access"))
            .header("Authorization", authorization)
            .header(HEADER, proof),
        account(),
        client
            .post(format!("{endpoint}&sessionId=conflict"))
            .bearer_auth(token)
            .header("x-jait-session-id", session),
    ] {
        let body = denied
            .json(&read)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(body["result"]["isError"], true, "{body}");
        assert!(!body.to_string().contains("configuredCredentials"));
    }
    assert_eq!(
        client
            .post(endpoint)
            .header(HEADER, proof)
            .json(&read)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    let signed = || acp().header(HEADER, proof);
    let list = signed()
        .json(&json!({"jsonrpc":"2.0","id":8,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let mut names = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    {
        assert_eq!(names, ["settings_get", "settings_update", "tools_execute"]);
        let scripted = signed()
            .json(&request(
                "tools_execute",
                json!({"code":r#"return call("settings.get", #{});"#}),
            ))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(scripted["result"]["isError"], true, "{scripted}");
        assert!(
            scripted
                .to_string()
                .contains("Unavailable tool: settings.get"),
            "{scripted}"
        );
    }
    let mut theme = String::new();
    for authorized in [signed(), account().header("x-jait-session-id", session)] {
        let body = authorized
            .json(&read)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(body["result"]["isError"], false, "{body}");
        let result =
            serde_json::from_str::<Value>(body["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(result["ok"], true);
        assert!(result["data"]["configuredCredentials"].is_array());
        for key in ["apiKeys", "userId"] {
            assert!(result["data"].get(key).is_none());
        }
        theme = result["data"]["theme"].as_str().unwrap_or_default().into();
    }
    let change = if theme == "light" { "dark" } else { "light" };
    let update = signed().json(&request("settings_update", json!({"theme":change})));
    let effect = tokio::spawn(async move {
        update
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    let approval = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let pending = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            if let Some(item) = pending["requests"].as_array().unwrap().first() {
                break item.clone();
            }
            assert!(
                !effect.is_finished(),
                "The account change finished without a prompt"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(approval["individualApproval"], true);
    assert_ne!(approval["canApproveForever"], true);
    let id = approval["id"].as_str().unwrap();
    client
        .post(format!("{base}/api/consent/{id}/approve"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let response = effect.await.unwrap();
    assert_eq!(response["result"]["isError"], false, "{response}");
    let body = signed()
        .json(&read)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let result =
        serde_json::from_str::<Value>(body["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap();
    assert_eq!(result["data"]["theme"], change);
}
