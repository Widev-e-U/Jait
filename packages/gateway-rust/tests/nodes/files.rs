//! Use a real Rust device and the primary's HTTP/WS policy boundary.
#[path = "commands.rs"]
mod commands;
#[path = "review.rs"]
mod review;
use super::{Gateway, LIMIT, command, event, node_ws_connect, owner, ready, set_grants, stop};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink};

async fn body(request: RequestBuilder) -> Value {
    request
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn node_command_scopes_file_operations_to_the_owner_session_and_live_grant() {
    let primary = Gateway::start();
    let client = Client::builder().no_proxy().timeout(LIMIT).build().unwrap();
    let token = owner(&primary, &client).await;
    let mut socket = node_ws_connect(&primary.base, Some(&token)).await;
    assert_eq!(
        event(&mut socket, "session.created").await["authenticated"],
        true
    );
    let mut device = ready(
        command(&primary)
            .arg(&primary.base)
            .args(["--name", "Files fixture"])
            .env("JAIT_PRIMARY_TOKEN", &token),
    )
    .await;
    let registration = event(&mut socket, "fs.node-registered").await;
    let id = registration["nodeId"].as_str().unwrap();
    let base = primary.directory.join("device-project");
    fs::create_dir(&base).unwrap();
    let post = |path: &str, input: Value| {
        client
            .post(format!("{}/api/{path}", primary.base))
            .bearer_auth(&token)
            .json(&input)
    };
    let project = body(post(
        "projects",
        json!({"title":"Files","rootPath":base,"nodeId":"gateway"}),
    ))
    .await;
    let session = body(post(
        "sessions",
        json!({"projectPath":base,"projectId":project["id"]}),
    ))
    .await;
    let call = |name: &str, input: Value, dry: bool| {
        post(
            "tools/execute",
            json!({"sessionId":session["id"],"tool":name,"input":input,"nodeId":id,"dryRun":dry}),
        )
    };
    let name = "dir/greet.txt";
    let args = json!({"path":name});
    let write = json!({"path":name,"content":"hello 🌏 hello"});
    assert_eq!(
        call("edit", write.clone(), false)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    set_grants(&mut socket, id, json!({"filesystem":true})).await;
    assert_eq!(
        body(call("edit", write.clone(), true)).await["data"]["dryRun"],
        true
    );
    for input in [
        json!({"nodeId":"gateway","path":name}),
        json!({"sessionId":"another","path":name}),
        json!({"projectRoot":primary.directory,"path":name}),
    ] {
        assert_eq!(
            call("edit", input, false).send().await.unwrap().status(),
            404
        );
    }
    assert!(!base.join("dir").exists());
    let run = |tool: &str, input: Value| body(call(tool, input, false));
    assert_eq!(run("file.write", write.clone()).await["data"]["size"], 14);
    assert_eq!(
        run("read", args.clone()).await["data"]["content"],
        write["content"]
    );
    assert_eq!(
        run(
            "file.patch",
            json!({"path":name,"search":"hello","replace":"hi"})
        )
        .await["data"]["matched"],
        true
    );
    assert_eq!(
        run(
            "file.patch",
            json!({"path":name,"search":"absent","replace":"no"})
        )
        .await["ok"],
        false
    );
    assert_eq!(
        run("file.read", json!({"path":base.join(name)})).await["data"]["content"],
        "hi 🌏 hello"
    );
    assert_eq!(
        run("file.stat", args.clone()).await["data"]["size"],
        "hi 🌏 hello".len()
    );
    assert_eq!(run("edit", write).await["ok"], true);
    fs::write(base.join("dir/image.png"), [0, 255, 1]).unwrap();
    assert_eq!(
        run("image.view", json!({"path":"dir/image.png"})).await["data"]["base64"],
        "AP8B"
    );
    let outside = primary.directory.join("outside");
    fs::write(&outside, "protected-needle").unwrap();
    fs::hard_link(&outside, base.join("dir/hard")).unwrap();
    symlink(&outside, base.join("dir/sym")).unwrap();
    fs::write(base.join("dir/.env.local"), "protected-needle").unwrap();
    for path in [
        "../outside",
        "dir/sym",
        "dir/hard",
        "dir/.env.local",
        "dir/.ssh/key",
    ] {
        for tool in [
            "file.write",
            "image.view",
            "read",
            "file.patch",
            "file.stat",
        ] {
            let denied = run(
                tool,
                json!({"path":path,"content":"invalid","search":"protected","replace":"invalid"}),
            )
            .await;
            assert_eq!(denied["ok"], false, "{tool} {path}");
            assert!(denied.get("data").is_none());
        }
    }
    assert_eq!(fs::read_to_string(outside).unwrap(), "protected-needle");
    assert!(!base.join("dir/.ssh").exists());
    let entries = run("file.list", json!({"path":"dir"})).await;
    let names: Vec<_> = entries["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["greet.txt", "image.png"]);
    let found = run("search", json!({"pattern":"hello","path":"dir"})).await;
    assert!(found["data"]["matches"].to_string().contains("greet.txt"));
    assert_eq!(
        run("file.search", json!({"pattern":"protected-needle"})).await["data"]["matches"],
        json!([])
    );
    let settings = |disabled: Value| {
        client
            .patch(format!("{}/api/auth/settings", primary.base))
            .bearer_auth(&token)
            .json(&json!({"disabled_tools":disabled}))
    };
    settings(json!(["file.read"]))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        call("read", args.clone(), false)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    settings(json!([]))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(run("read", args.clone()).await["ok"], true);
    set_grants(&mut socket, id, json!({"filesystem":false})).await;
    assert_eq!(
        call("file.read", args, false)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    commands::check(&mut socket, id, &base, &call).await;
    review::Review {
        client: &client,
        token: &token,
        base: &primary.base,
        session: session["id"].as_str().unwrap(),
        node: id,
        root: &base,
    }
    .check(&mut socket)
    .await;
    stop(&mut device).await;
}
