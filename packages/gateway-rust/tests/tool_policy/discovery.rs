//! Exercise discovery against the executable, without a remote model or any device.
use super::{Gateway, prepare_native_chat};
use axum::{Json, Router, response::IntoResponse, routing::post};
use serde_json::{Value, json};
use std::time::Duration;

const QUESTION: &str = "Which of my machines can you access over SSH?";
const WAKE: &str = "Can we activate Wake-on-LAN on all my devices?";

fn isolated_gateway() -> Gateway {
    Gateway::start_with(|_, root| {
        let project_skill = root.join(".jait/skills/project-only");
        std::fs::create_dir_all(&project_skill).unwrap();
        std::fs::write(
            project_skill.join("SKILL.md"),
            "---\nname: Project Only\ndescription: hidden project workflow\n---\nproject-only-body",
        )
        .unwrap();
        let skills = root.join("packages/gateway/skills");
        std::fs::create_dir_all(skills.join("machines")).unwrap();
        std::fs::write(
            skills.join("machines/SKILL.md"),
            include_str!("../../../gateway/skills/machines/SKILL.md"),
        )
        .unwrap();
        std::fs::create_dir_all(skills.join("manual")).unwrap();
        std::fs::write(skills.join("manual/SKILL.md"),
            "---\nname: manual\ndescription: hidden workflow\ndisable-model-invocation: true\n---\nmanual-only-body").unwrap();
    })
}

fn add_host(gateway: &Gateway) {
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch(
        "INSERT INTO network_hosts(ip,hostname,open_ports,ssh_reachable,providers,first_seen_at,last_seen_at,scanned_at)
        VALUES ('192.0.2.19','storage-guest','[22]',1,'[]','2026-03-19T00:00:00Z',
                '2026-03-19T00:00:00Z','2026-03-19T00:00:00Z');"
    ).unwrap();
}

fn assert_inventory(result: &Value) {
    assert_eq!(result["ok"], true, "{result}");
    let rows = result["data"]["machines"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["kind"], "gateway");
    let host = &rows[1];
    assert_eq!(host["address"], "192.0.2.19");
    assert_eq!(host["name"], "storage-guest");
    assert_eq!(host["source"], "saved");
    assert_eq!(host["sshPortObserved"], true);
    assert!(host["online"].is_null() && host["lastSshOperation"].is_null());
    assert!(host["nodeId"].is_null() && host["grantedMethods"].is_null());
}

#[tokio::test]
async fn chat_discovery_resolves_machine_and_skill_workflows_and_rechecks_disablement() {
    let gateway = isolated_gateway();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (token, session) = prepare_native_chat(&client, &gateway, "http://127.0.0.1:1/v1").await;
    add_host(&gateway);
    let request = async |tool: &str, input: Value| {
        client
            .post(format!("{}/api/tools/execute", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"sessionId":session,"tool":tool,"input":input}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let mcp = async |name: &str, input: Value| {
        let body = client.post(format!("{}/mcp",gateway.base)).bearer_auth(&token)
            .header("x-jait-session-id",&session)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":input}}))
            .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
        body["result"].clone()
    };
    let desktops = request("computer.targets", json!({})).await;
    assert_eq!(desktops["data"]["targets"], json!([]), "{desktops}");
    let inventory = request("network.machines", json!({})).await;
    assert_inventory(&inventory);

    // The map and the chat share evidence, including isolation of legacy records.
    let map = client
        .get(format!("{}/api/network/topology", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        map["hosts"][0]["ip"],
        inventory["data"]["machines"][1]["address"]
    );
    let owner_snapshot = client
        .get(format!("{}/api/environment/snapshot", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let saved = &owner_snapshot["snapshot"]["networkHosts"][0];
    assert_eq!(saved["ip"], map["hosts"][0]["ip"]);
    assert_eq!(saved.get("alive"), Some(&Value::Null));
    let invite = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = client.post(format!("{}/api/auth/register",gateway.base))
        .json(&json!({"username":"other","password":"fixture-password","invitation":invite["invitation"]}))
        .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
    let other = other["access_token"].as_str().unwrap();
    let session2 = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(other)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other_result = client
        .post(format!("{}/api/tools/execute", gateway.base))
        .bearer_auth(other)
        .json(&json!({"sessionId":session2["id"],"tool":"network.machines","input":{}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(other_result["ok"], true, "{other_result}");
    assert_eq!(other_result["data"]["sources"]["hosts"], 0);
    assert!(!other_result.to_string().contains("storage-guest"));
    let owner_skill = request("skills.read", json!({"id":"project-only"})).await;
    assert!(
        owner_skill.to_string().contains("project-only-body"),
        "{owner_skill}"
    );
    let other_skill = client
        .post(format!("{}/api/tools/execute", gateway.base))
        .bearer_auth(other)
        .json(
            &json!({"sessionId":session2["id"],"tool":"skills.read","input":{"id":"project-only"}}),
        )
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_ne!(other_skill["ok"], true);
    assert!(!other_skill.to_string().contains("project-only-body"));
    let other_map = client
        .get(format!("{}/api/network/topology", gateway.base))
        .bearer_auth(other)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(other_map["hosts"], json!([]));
    let snapshot = client
        .get(format!("{}/api/environment/snapshot", gateway.base))
        .bearer_auth(other)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(snapshot["snapshot"]["networkHosts"], json!([]));
    assert_ne!(
        request("network.machines", json!({"userId":"different"})).await["ok"],
        true
    );
    let first = request("network.machines", json!({"limit":1})).await;
    assert_eq!(first["data"]["nextOffset"], 1);
    let last = request("network.machines", json!({"offset":1})).await;
    assert_eq!(last["data"]["machines"][0]["name"], "storage-guest");
    assert!(last["data"]["nextOffset"].is_null());

    for query in [
        QUESTION,
        WAKE,
        "can we activate wake on lan on all my devices?",
        "Which of my machines can you access?",
        "my servers",
        "SSH",
        "Tailscale",
        "meine Server",
        "Welche Rechner kannst du erreichen?",
        "Mit welchen Geräten bist du verbunden?",
        "Can you see my NAS?",
        "List the computers in my network",
        "What hosts are on my network?",
        "Show my PCs",
    ] {
        let result = request("jait.catalog", json!({"query":query})).await;
        assert_eq!(
            result["data"]["pages"][0]["id"], "network",
            "{query}: {result}"
        );
        assert_eq!(
            result["data"]["matches"][0]["name"], "network.machines",
            "{query}: {result}"
        );
    }
    let search = request(
        "tools.search",
        json!({"queries":["SSH","Wake-on-LAN","network.machines","skills.search","skills.read"]}),
    )
    .await;
    for (index, expected) in [
        "network.machines",
        "network.machines",
        "network.machines",
        "skills.search",
        "skills.read",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            search["data"]["results"][index]["names"][0], expected,
            "{search}"
        );
    }
    for (category, key) in [
        ("network", "**network.machines**"),
        ("skills", "**skills.search**"),
    ] {
        let filtered = mcp("tools_list", json!({"category":category})).await;
        assert_eq!(filtered["isError"], false, "{filtered}");
        let result: Value =
            serde_json::from_str(filtered["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["data"]["categories"], json!([category]));
        assert!(result["data"]["catalogue"].as_str().unwrap().contains(key));
    }
    let jobs = request("jait.catalog", json!({"pageId":"jobs"})).await;
    let feature = &jobs["data"]["pages"][0]["features"][0];
    assert_ne!(feature["availability"], "available");
    assert_eq!(feature["toolAvailability"], "unavailable");
    let known = mcp("network_machines", json!({})).await;
    assert_eq!(known["isError"], false, "{known}");
    assert_inventory(&serde_json::from_str(known["content"][0]["text"].as_str().unwrap()).unwrap());

    // The scripted transport must resolve the same permitted tool as a direct call.
    let script = mcp(
        "tools_execute",
        json!({"code":r#"let c=call("jait.catalog", #{query:"my servers"}); return call(c.data.matches[0].name, #{});"#}),
    )
    .await;
    assert_eq!(script["isError"], false, "{script}");
    let script: Value =
        serde_json::from_str(script["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_inventory(&script["data"]);

    let skills = request("skills.search", json!({"query":"Wake-on-LAN"})).await;
    assert_eq!(skills["data"]["matches"][0]["id"], "machines", "{skills}");
    let loaded = mcp("skills_read", json!({"id":"machines"})).await;
    assert_eq!(loaded["isError"], false, "{loaded}");
    assert!(loaded.to_string().contains("network.machines"));
    for id in ["manual", "../manual", "/etc/passwd", "machines/SKILL.md"] {
        let refused = request("skills.read", json!({"id":id})).await;
        assert_ne!(refused["ok"], true, "{refused}");
        assert!(!refused.to_string().contains("manual-only-body"));
    }
    let bundled = gateway
        .directory
        .join("packages/gateway/skills/machines/SKILL.md");
    std::fs::write(&bundled,
        "---\nname: machines\ndescription: changed workflow\ndisable-model-invocation: true\n---\nchanged-private-body").unwrap();
    let changed = request("skills.read", json!({"id":"machines"})).await;
    assert_ne!(changed["ok"], true);
    assert!(!changed.to_string().contains("changed-private-body"));
    std::fs::write(
        &bundled,
        include_str!("../../../gateway/skills/machines/SKILL.md"),
    )
    .unwrap();
    client
        .patch(format!("{}/api/skills/machines", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"enabled":false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let hidden = request("skills.search", json!({"query":"machines"})).await;
    assert_eq!(hidden["data"]["matches"], json!([]));
    assert_ne!(
        request("skills.read", json!({"id":"machines"})).await["ok"],
        true
    );

    client.patch(format!("{}/api/auth/settings",gateway.base)).bearer_auth(&token)
        .json(&json!({"disabled_tools":["network.machines","skills.read","skills.search","terminal.run"]}))
        .send().await.unwrap().error_for_status().unwrap();
    let unavailable = request("jait.catalog", json!({"query":QUESTION})).await;
    let recommendation = &unavailable["data"]["recommendations"][0];
    assert_eq!(
        recommendation["toolAvailability"], "unavailable",
        "{unavailable}"
    );
    assert_eq!(recommendation["availableToolRefs"], json!([]));
    assert_ne!(request("network.machines", json!({})).await["ok"], true);
    let after = request("tools.list", json!({"category":"network"})).await;
    assert_eq!(after["ok"], true, "{after}");
    assert!(!after.to_string().contains("**network.machines**"));
    let chat = request("jait.catalog", json!({"pageId":"chat"})).await;
    let workspace = chat["data"]["pages"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "workspace")
        .unwrap();
    assert!(
        !workspace["availableToolRefs"]
            .to_string()
            .contains("terminal")
    );
    // Valid requests must be refused by policy, even for an enabled project skill.
    for (name, args) in [
        ("network_machines", json!({})),
        ("skills_search", json!({"query":"project-only"})),
        ("skills_read", json!({"id":"project-only"})),
    ] {
        let denied = mcp(name, args).await;
        assert_eq!(denied["isError"], true, "{name}");
        assert!(!denied.to_string().contains("project-only-body"));
    }
    let skills = request("tools.list", json!({"category":"skills"})).await;
    assert_eq!(skills["ok"], true, "{skills}");
    for name in ["skills.read", "skills.search"] {
        assert!(!skills.to_string().contains(&format!("**{name}**")));
    }
    let nested = mcp(
        "tools_execute",
        json!({"code":"return call(\"network.machines\", #{});"}),
    )
    .await;
    assert!(!nested.to_string().contains("storage-guest"), "{nested}");
}

#[tokio::test]
async fn native_chat_discovery_promotes_the_real_inventory_schema_after_catalog_lookup() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let fixture = Router::new().route("/v1/chat/completions",post(move |Json(body):Json<Value>| {
        let tx = tx.clone();
        async move {
            if body["stream"] != true {
                return Json(json!({"choices":[{"message":{"content":"Local fixture"}}]})).into_response();
            }
            let message = body["messages"].as_array().unwrap().last().unwrap();
            let action = if message["role"] == "user" && message["content"].to_string().contains(QUESTION) {
                tx.send(("initial",body["tools"].clone(),body["messages"].clone())).unwrap();
                Some(("lookup","jait_catalog",json!({"query":QUESTION})))
            } else if message["role"] == "tool" && message["tool_call_id"] == "lookup" {
                tx.send(("catalog",body["tools"].clone(),message["content"].clone())).unwrap();
                Some(("inventory","network_machines",json!({})))
            } else {
                if message["role"] == "tool" && message["tool_call_id"] == "inventory" {
                    tx.send(("result",Value::Null,message["content"].clone())).unwrap();
                }
                None
            };
            let frame = if let Some((id,name,args))=action {
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function",
                    "function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]})
            } else {
                json!({"choices":[{"delta":{"content":"Inventory checked."},"finish_reason":"stop"}]})
            };
            ([("content-type","text/event-stream")],format!("data: {frame}\n\ndata: [DONE]\n\n")).into_response()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let gateway = isolated_gateway();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, session) = prepare_native_chat(&client, &gateway, &model).await;
    add_host(&gateway);
    let chat = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(owner)
        .json(&json!({"sessionId":session,"content":QUESTION}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    server.abort();
    let (stage, menu, prompt) = rx.try_recv().expect("initial model request");
    assert_eq!(stage, "initial");
    let offers = |tools: &Value, name: &str| {
        tools
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == name)
    };
    assert!(offers(&menu, "jait_catalog"));
    assert!(prompt.to_string().contains("network.machines"));
    assert!(!prompt.to_string().contains("storage-guest"));
    let (stage, menu, catalog) = rx.try_recv().expect("catalog turn");
    assert_eq!(stage, "catalog");
    assert!(offers(&menu, "network_machines"), "{catalog}");
    let (stage, _, output) = rx.try_recv().expect("inventory turn");
    assert_eq!(stage, "result");
    assert_inventory(&serde_json::from_str(output.as_str().unwrap()).unwrap());
    assert!(chat.contains("Inventory checked."), "{chat}");
}
