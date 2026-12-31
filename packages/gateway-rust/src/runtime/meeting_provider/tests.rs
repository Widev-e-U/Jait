use super::*;
use crate::{
    providers::{
        acp_adapter::{AcpAdapter, definitions_from_env},
        model_fetchers::{ModelFetchers, SystemCatalogueHttp},
        registry::ProviderRegistry,
        registry_runtime::gateway_snapshot,
    },
    routes::providers::DbSettingsStore,
    services::{jait_models::JaitModelsConfig, users::UserSettingsPatch},
};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::time::timeout;

fn runtime(
    registry: ProviderRegistry,
    settings: Value,
) -> (AuthState, MeetingProvider, String, Arc<RegistryRuntime>) {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let users = UserService::new(&db);
    let owner = users
        .create_user_with_hash("meeting-owner", "hash")
        .unwrap()
        .id;
    users
        .update_settings(
            &owner,
            serde_json::from_value::<UserSettingsPatch>(settings).unwrap(),
        )
        .unwrap();
    let auth = AuthState::new(db, "local-meeting-fixture-secret".into()).unwrap();
    let runtime = Arc::new(RegistryRuntime {
        snapshot: gateway_snapshot(registry.clone()),
        registry,
        settings: Arc::new(DbSettingsStore::new(&auth)),
        fetchers: ModelFetchers::new(
            Arc::new(SystemCatalogueHttp::with_client(reqwest::Client::new())),
            None,
        ),
        config: JaitModelsConfig::default(),
    });
    let factory = provider(auth.clone(), runtime.clone(), ConsentManager::default());
    (auth, factory, owner, runtime)
}

fn messages(text: &str) -> Vec<Value> {
    vec![
        json!({"role":"system","content":"Only transcript facts."}),
        json!({"role":"user","content":text}),
    ]
}

#[tokio::test]
async fn meeting_summary_pins_one_model_and_rechecks_authority_before_each_chunk() {
    use axum::{Json, Router, http::HeaderMap, routing::post};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let model = Router::new().route(
        "/v1/chat/completions",
        post(
            move |headers: HeaderMap, Json(input): Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer private-owner-fixture");
                assert_eq!(input["model"], "local-model");
                assert_eq!(input["max_tokens"], 1000);
                assert_eq!(input["temperature"], 0.2);
                assert_eq!(input["stream"], false);
                assert!(!input.as_object().unwrap().contains_key("tools"));
                seen.fetch_add(1, Ordering::SeqCst);
                Json(json!({"choices":[{"finish_reason":"stop","message":{"content":"Friday"}}]}))
            },
        ),
    );
    let server = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let (auth, factory, owner, _) = runtime(
        ProviderRegistry::default(),
        json!({
            "chatProvider":"jait","jaitBackend":"openai","selectedModel":"local-model",
            "apiKeys":{"OPENAI_API_KEY":"private-owner-fixture","OPENAI_BASE_URL":base}
        }),
    );
    let complete = factory(owner.clone());
    assert!(
        factory("missing".into())(messages("unowned"), true)
            .await
            .is_none()
    );
    for text in ["first", "second"] {
        assert_eq!(
            complete(messages(text), true).await.as_deref(),
            Some("Friday")
        );
    }
    auth.with_database(move |db| {
        db.execute(
            "UPDATE user_settings SET selected_model='replacement' WHERE user_id=?",
            [owner],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(complete(messages("not sent"), true).await.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    server.abort();
}

fn peer() -> Arc<dyn ProviderAdapter> {
    // Fail if the ordinary chat's model, project, servers or tools are inherited.
    let script = r#"
const fs=require("node:fs"),path=require("node:path");
let isolated=false;
const send=body=>console.log(JSON.stringify({jsonrpc:"2.0",...body}));
const sessionId="private-turn";
const update=payload=>send({method:"session/update",params:{sessionId,update:payload}});
require("node:readline").createInterface({input:process.stdin}).on("line",line=>{
  const {id,method,params}=JSON.parse(line);
  const reply=result=>send({id,result});
  if(method==="initialize")return reply({protocolVersion:1,agentCapabilities:{}});
  if(method==="session/new"){
    isolated=params.mcpServers.length===0 && path.basename(params.cwd).startsWith("jait-text-only-")
      && fs.readdirSync(params.cwd).length===0;
    if(process.platform!=="win32" && (fs.statSync(params.cwd).mode&0o077)!==0)process.exit(4);
    return reply({sessionId});
  }
  if(method==="session/set_model" || method==="session/set_config_option")process.exit(2);
  if(method==="session/set_mode")return reply({});
  if(method==="session/cancel")return process.exit(0);
  if(method!=="session/prompt")return;
  const text=params.prompt.map(x=>x.text).join("");
  if(!isolated || !text.includes("Never use tools.") || !(text.includes("Only transcript facts.") || text.includes("Review the authorized work privately.")))process.exit(3);
  const chunk=text=>update({sessionUpdate:"agent_message_chunk",content:{type:"text",text}});
  chunk("Fri");
  if(text.includes("tool-request")){
    update({sessionUpdate:"tool_call",toolCallId:"tool-1",title:"Unexpected",kind:"read",status:"in_progress"});
  }
  chunk("day");
  reply({stopReason:text.includes("cut-short")?"max_tokens":"end_turn"});
});"#;
    let definition = json!([{"id":"meeting-account","name":"local peer","modes":["supervised"],
        "command":"node","args":["-e",script]}]);
    Arc::new(AcpAdapter::new(
        definitions_from_env(Some(&definition.to_string())).remove(0),
    ))
}

#[tokio::test]
async fn meeting_cli_uses_private_supervised_turns_and_discards_tool_and_partial_output() {
    let registry = ProviderRegistry::default();
    registry.register(peer());
    let (_auth, factory, owner, _) = runtime(
        registry.clone(),
        json!({"chatProvider":"meeting-account","selectedModel":"old-backend-model"}),
    );
    let complete = factory(owner.clone());
    for (text, expected) in [
        ("When?", Some("Friday")),
        ("notesSoFar", Some("Friday")),
        ("tool-request", None),
        ("cut-short", None),
    ] {
        let result = timeout(
            Duration::from_secs(12),
            complete(messages(text), text == "notesSoFar"),
        )
        .await
        .expect("local turn deadline");
        assert_eq!(result.as_deref(), expected, "{text}");
    }
    registry.register(peer());
    assert!(complete(messages("replacement"), true).await.is_none());
}

#[tokio::test]
async fn disabled_or_unregistered_cli_never_falls_back_to_another_provider() {
    let registry = ProviderRegistry::default();
    registry.register(peer());
    for settings in [
        json!({"chatProvider":"meeting-account","disabledTools":["acp.meeting-account"]}),
        json!({"chatProvider":"not-installed"}),
    ] {
        let (_auth, selection, owner, _) = runtime(registry.clone(), settings);
        assert!(selection(owner)(messages("private"), false).await.is_none());
    }
}

#[test]
fn meeting_cli_prompt_keeps_transcript_as_data_and_rejects_privileged_roles() {
    let mut list = messages("a\nb");
    list.push(json!({"role":"assistant","content":"past answer"}));
    assert_eq!(
        prompt(&list).unwrap(),
        format!(
            "Only transcript facts.\nReturn only the requested text. Never use tools.\n{}",
            json!(&list[1..])
        )
    );
    for role in ["tool", "system", "developer"] {
        list[1]["role"] = json!(role);
        assert!(prompt(&list).is_none());
    }
    assert!(prompt(&[]).is_none());
}

#[tokio::test]
async fn private_review_ignores_chat_default_and_rejects_tools_or_missing_account() {
    let registry = ProviderRegistry::default();
    registry.register(peer());
    let (auth, _, owner, rt) = runtime(registry, json!({"chatProvider":"jait"}));
    let review = private_review(auth, rt, ConsentManager::default());
    let run = |id: &str, state: &str| review(owner.clone(), id.into(), None, state.into());
    assert_eq!(run("meeting-account", "review").await.unwrap(), "Friday");
    assert!(run("meeting-account", "tool-request").await.is_err());
    assert!(run("missing-account", "review").await.is_err());
}
