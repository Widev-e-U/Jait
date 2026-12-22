//! Exercise title generation through a short-lived real ACP child. All test
//! credentials and both providers live in the isolated gateway fixture.
use super::{Duration, Gateway, Value, json};
const AGENT: &str = r#"
import json,pathlib,sys
def request(method):
    msg=json.loads(input())
    assert msg["method"]==method
    return msg
def send(**msg): print(json.dumps(dict(jsonrpc="2.0",**msg)),flush=True)
init=request("initialize")
send(id=init["id"],result={"protocolVersion":1})
new=request("session/new")
assert new["params"]["mcpServers"]==[]
assert pathlib.Path(new["params"]["cwd"]).resolve()==pathlib.Path.cwd()
send(id=new["id"],result={"sessionId":"isolated"})
model=request("session/set_config_option")
assert model["params"]["configId"]=="model"
assert model["params"]["value"]=="test-selection"
send(id=model["id"],result={"configOptions":[]})
prompt=request("session/prompt")
text=prompt["params"]["prompt"][0]["text"]
assert text.startswith("Reply with ONLY a short task title")
assert "chat-recovery-context" not in text
with open("title-log","a") as log: print(text.splitlines()[-1],file=log)
if text.endswith("Ask for permission"):
    send(id="forbidden",method="session/request_permission",params={"sessionId":"isolated","toolCall":{"title":"No tools","toolCallId":"no","kind":"edit"},"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]})
    for line in sys.stdin:
        data=json.loads(line)
        if data.get("method")=="session/cancel": break
        if data.get("result",{}).get("outcome",{}).get("optionId")=="allow": pathlib.Path("unexpected-approval").touch()
else:
    if text.endswith("Attempt a tool"):
        send(method="session/update",params={"sessionId":"isolated","update":{"sessionUpdate":"tool_call","toolCallId":"no","title":"No tools","kind":"read","status":"in_progress"}})
    for word in ["Title: New ", "release checklist."]:
        send(method="session/update",params={"sessionId":"isolated","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":word}}})
    send(id=prompt["id"],result={"stopReason":"end_turn"})
sys.stdin.read()
"#;

#[tokio::test]
async fn generate_title_uses_selected_supervised_acp_without_tools_and_keeps_api_fallback() {
    let providers = json!([
        {"id":"title-fixture","command":"/usr/bin/python3","args":["-u","-c",AGENT],"modes":["supervised"],"auth":false},
        {"id":"unrestricted-only","command":"/usr/bin/python3","args":["-u","-c",AGENT],"modes":["full-access"],"auth":false}
    ]);
    let model=axum::Router::new().route("/v1/chat/completions",axum::routing::post(|axum::Json(body):axum::Json<Value>|async move{
        assert_eq!(body["messages"].as_array().unwrap().len(),2);
        axum::Json(json!({"choices":[{"message":{"role":"assistant","content":"Title: API fallback title"},"finish_reason":"stop"}]}))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let gateway = Gateway::start_with_env(&[("JAIT_ACP_PROVIDERS", &providers.to_string())]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let account = client
        .post(url("auth/register"))
        .json(&json!({"username":"title-owner","password":"title-only-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let owner = account["access_token"].as_str().unwrap();
    client.patch(url("auth/settings")).bearer_auth(owner).json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"fixture-key"},"selected_model":"test-selection"})).send().await.unwrap().error_for_status().unwrap();
    let post = |path: &str, data: Value| {
        let req = client.post(url(path)).bearer_auth(owner).json(&data);
        async move {
            req.send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    for (provider, prompt, expected) in [
        (
            " title-fixture ",
            "Draft the release",
            "New release checklist",
        ),
        ("title-fixture", "Attempt a tool", "API fallback title"),
        ("title-fixture", "Ask for permission", "API fallback title"),
        (
            "unrestricted-only",
            "No supervised access",
            "API fallback title",
        ),
    ] {
        let session = post("sessions", json!({})).await;
        let endpoint = format!(
            "sessions/{}/generate-title",
            session["id"].as_str().unwrap()
        );
        let reply = post(
            &endpoint,
            json!({"provider":provider,"model":"test-selection","prompt":prompt}),
        )
        .await;
        assert_eq!(reply["generated"], true, "{reply}");
        assert_eq!(reply["session"]["name"], expected, "{reply}");
        let repeat = post(
            &endpoint,
            json!({"provider":provider,"model":"test-selection","prompt":"Already named"}),
        )
        .await;
        assert_eq!(repeat["generated"], false);
        assert_eq!(repeat["session"]["name"], expected);
    }
    client
        .patch(url("auth/settings"))
        .bearer_auth(owner)
        .json(&json!({"disabled_tools":["acp.title-fixture"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session = post("sessions", json!({})).await;
    let endpoint = format!(
        "sessions/{}/generate-title",
        session["id"].as_str().unwrap()
    );
    let disabled = post(
        &endpoint,
        json!({"provider":"title-fixture","model":"test-selection","prompt":"Draft a disabled provider title"}),
    )
    .await;
    assert_eq!(disabled["generated"], true, "{disabled}");
    assert_eq!(disabled["session"]["name"], "API fallback title");

    let log = std::fs::read_to_string(gateway.directory.join("title-log")).unwrap();
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["Draft the release", "Attempt a tool", "Ask for permission"]
    );
    let pending = client
        .get(url("consent/pending"))
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(pending["requests"], json!([]));
    assert!(!gateway.directory.join("unexpected-approval").exists());
    server.abort();
}
