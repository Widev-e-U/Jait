#[path = "../src/internal_driver.rs"]
mod internal_driver;
use jait_gateway::providers::jait_mcp::*;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
fn compare(raw: Vec<Option<String>>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = root
        .join(".jait/artifacts/gateway-rust/provider-mcp")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    let calls = raw
        .iter()
        .map(|r| match r {
            Some(r) => json!({"op":"nativemcp.merge","raw":r}),
            None => json!({"op":"nativemcp.merge"}),
        })
        .collect::<Vec<_>>();
    let expected =
        internal_driver::call(&root, &dir, json!({"version":1,"calls":calls}), &|| false).unwrap();
    for (i, r) in raw.iter().enumerate() {
        let actual = merge_jait_codex_config(r.as_deref());
        assert_eq!(json!(actual), expected[i], "config {r:?}");
        let parsed = serde_json::from_str::<Value>(&actual);
        if let Ok(Value::Object(_)) = parsed {
            assert_eq!(
                actual,
                merge_jait_codex_config(Some(&actual)),
                "idempotence"
            );
        }
    }
}
#[test]
fn malformed_non_object_and_ecmascript_whitespace_configs() {
    compare(vec![
        None,
        Some("".into()),
        Some(" \n\t".into()),
        Some("\u{feff}\u{a0}".into()),
        Some("null".into()),
        Some("true".into()),
        Some("7".into()),
        Some("[]".into()),
        Some(" \"x\" ".into()),
        Some("{bad".into()),
        Some("\u{feff}{}".into()),
        Some("\u{85}".into()),
    ]);
}
#[test]
fn nested_config_preserves_fields_filters_namespaces_and_is_idempotent() {
    compare(vec![
  Some("{}".into()),
  Some(r#"{"model":"fixture","features":{"other":true,"code_mode":{"enabled":false,"direct_only_tool_namespaces":["x","mcp__jait_core","x",null,7,"","mcp__jait_core"],"tail":1}},"last":2}"#.into()),
  Some(r#"{"features":[],"keep":{"foo":1}}"#.into()),
  Some(r#"{"features":{"code_mode":null,"enabled":true}}"#.into()),
  Some(r#"{"features":{"code_mode":{"direct_only_tool_namespaces":"x"}}}"#.into()),
  Some(r#"{"__proto__":{"safe":true},"features":{"__proto__":{},"code_mode":{"__proto__":{},"direct_only_tool_namespaces":["__proto__","constructor"]}}}"#.into()),
 ]);
}
#[test]
fn json_stringify_preserves_key_order_numeric_boundaries_and_unicode() {
    compare(vec![
  Some(r#"{"z":1,"2":"two","1":"one","0001":"zeroes","4294967295":"max","features":{"2":2,"1":1,"code_mode":{"2":2,"1":1}}}"#.into()),
  Some(r#"{"z":1,"a":-0.0,"features":{"code_mode":{"direct_only_tool_namespaces":["🦀","é","é"]}},"x":1e21,"small":1e-7,"large":9007199254740993}"#.into()),
  Some(r#"{"features":{"code_mode":{"direct_only_tool_namespaces":["a"]}},"features":{"code_mode":{"direct_only_tool_namespaces":["b"]}}}"#.into()),
 ]);
}
#[test]
fn mcp_names_match_reference() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = root
        .join(".jait/artifacts/gateway-rust/provider-mcp")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    let expected = internal_driver::call(
        &root,
        &dir,
        json!({"version":1,"calls":[{"op":"nativemcp.constants"}]}),
        &|| false,
    )
    .unwrap();
    assert_eq!(
        json!([
            JAIT_CORE_MCP_SERVER_NAME,
            JAIT_DEFERRED_MCP_SERVER_NAME,
            JAIT_CORE_CODE_MODE_NAMESPACE,
            OMNIROUTE_MCP_SERVER_NAME
        ]),
        expected[0]
    );
}

#[tokio::test]
async fn tool_calls_match_reference_for_advertised_names_and_collisions() {
    use jait_gateway::routes::mcp_server::{
        McpToolCatalog, McpToolContext, McpToolDescriptor, McpToolOutcome, McpToolSource, ToolSet,
        handle_request,
    };
    use std::sync::Mutex;

    struct Fixture {
        advertised: Vec<McpToolDescriptor>,
        registered: Vec<McpToolDescriptor>,
        disabled: std::collections::HashSet<String>,
        executed: Mutex<Vec<String>>,
    }

    impl McpToolSource for Fixture {
        fn list(&self) -> Vec<McpToolDescriptor> {
            self.advertised.clone()
        }

        fn catalog_for_context<'a>(
            &'a self,
            ctx: &'a McpToolContext,
        ) -> futures_util::future::BoxFuture<'a, Result<McpToolCatalog<'a>, String>> {
            Box::pin(async move {
                Ok(McpToolCatalog {
                    scoped: self.list_for_context(ctx).await?,
                    disabled: self.disabled.clone(),
                })
            })
        }

        fn get(&self, name: &str) -> Option<McpToolDescriptor> {
            self.registered
                .iter()
                .find(|tool| tool.name == name)
                .cloned()
        }

        fn execute<'a>(
            &'a self,
            name: &'a str,
            _args: Value,
            _ctx: McpToolContext,
        ) -> futures_util::future::BoxFuture<'a, Result<McpToolOutcome, String>> {
            Box::pin(async move {
                self.executed.lock().unwrap().push(name.to_owned());
                Ok(McpToolOutcome::text(name))
            })
        }
    }

    let names = [
        ("fixture.open_item", false),
        ("fixture.read_item", false),
        ("fixture_read.item", false),
        ("fixture.sort.list", false),
        ("fixture_sort_list", false),
        ("fixture.sort_list", false),
        ("user.notify", false),
        ("fixture.hidden_item", true),
        ("jait.catalog", false),
    ];
    let registered: Vec<_> = names
        .iter()
        .map(|(name, _)| {
            let mut tool = McpToolDescriptor::new(name);
            tool.core = matches!(*name, "jait.catalog" | "user.notify");
            tool.description = name.to_string();
            tool
        })
        .collect();
    let advertised = registered
        .iter()
        .zip(names)
        .filter(|(_, (_, hidden))| !hidden)
        .map(|(tool, _)| tool.clone())
        .collect();
    let mut fixture = Fixture {
        disabled: Default::default(),
        advertised,
        registered,
        executed: Mutex::default(),
    };
    let requests = [
        ("fixture_open_item", "all", None),
        ("fixture_read_item", "all", None),
        ("fixture.read_item", "all", None),
        ("fixture_sort_list", "all", None),
        ("fixture_hidden_item", "all", None),
        ("fixture_open_item", "core", None),
        ("fixture_open_item", "deferred", None),
        ("jait_catalog", "core", None),
        ("jait_catalog", "deferred", None),
        ("", "all", None),
        ("", "core", None),
        ("", "deferred", None),
        ("", "all", Some("fixture.sort.list")),
        ("", "all", Some("fixture.read_item")),
        ("fixture_sort_list", "all", Some("fixture.sort.list")),
        ("fixture.sort_list", "all", Some("fixture.sort.list")),
        ("fixture.sort_list", "all", None),
        ("fixture_read_item", "all", Some("fixture.read_item")),
        ("user_notify", "core", None),
    ];
    let call = json!({
        "op":"nativemcp.toolCalls",
        "tools": names.map(|(name, hidden)| json!({"name":name,"hidden":hidden})),
        "requests": requests.map(|(name, set, disabled)| json!({"name":name,"set":set,"disabled":disabled})),
    });
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = root
        .join(".jait/artifacts/gateway-rust/provider-mcp")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    let expected =
        internal_driver::call(&root, &dir, json!({"version":1,"calls":[call]}), &|| false).unwrap();
    let mut context = McpToolContext::default();
    context.session_id = Some("fixture".into());
    let mut results = Vec::new();
    for (name, set, disabled) in requests {
        fixture.disabled = disabled.into_iter().map(str::to_owned).collect();
        let method = if name.is_empty() {
            "tools/list"
        } else {
            "tools/call"
        };
        let request =
            json!({"jsonrpc":"2.0","id":1,"method":method,"params":{"name":name,"arguments":{}}});
        let response = handle_request(
            &request,
            Some(&fixture),
            "2025-03-26",
            &context,
            ToolSet::parse(Some(set)),
        )
        .await;
        if name.is_empty() {
            let listing: Vec<_> = response["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| json!([tool["name"], tool["description"]]))
                .collect();
            results.push(json!(listing));
        } else {
            results.push(response["result"].clone());
        }
    }
    let executed = fixture.executed.into_inner().unwrap();
    assert_eq!(
        executed,
        [
            "fixture.open_item",
            "fixture.read_item",
            "fixture.sort.list",
            "fixture.open_item",
            "jait.catalog",
            "fixture.sort_list",
            "fixture.sort_list",
            "user.notify",
        ]
    );
    assert_eq!(json!({"results":results,"executed":executed}), expected[0]);
}

#[test]
fn acp_tool_cards_resolve_live_registered_names_like_typescript() {
    use jait_gateway::{
        providers::{
            acp_provider::{AcpEvent, SessionUpdateMapper},
            codex_event_mapper::ProviderEvent,
        },
        routes::mcp_server::find_registered_mcp_tool_name,
    };
    use std::sync::{Arc, Mutex};

    let registered = "fixture.future_tool_with_underscores";
    let collision = "fixture.future_tool.with_underscores";
    let alias = "fixture_future_tool_with_underscores";
    let a = json!({"title":"Own title","server":"jait_core","tool":"todo"});
    let tools = [registered, collision, "jait.catalog"];
    let steps = [
        json!({"update":{"sessionUpdate":"tool_call","toolCallId":"exact", "name":format!("mcp__jait__{registered}"), "title":"Run mcp_jait_core_jait_catalog", "rawInput":a}}),
        json!({"update":{"sessionUpdate":"tool_call_update","toolCallId":"ambiguous", "name":format!("mcp__jait__{alias}")}}),
        json!({"remove":collision}),
        json!({"update":{"sessionUpdate":"tool_call_update","toolCallId":"unique", "title":format!("Run \u{feff}default_api:mcp.jait.{alias}")}}),
        json!({"update":{"sessionUpdate":"tool_call","toolCallId":"core", "title":format!("mcp__jait_core__{alias}")}}),
        json!({"update":{"sessionUpdate":"tool_call","toolCallId":"wrapped", "name":format!("mcp__jait__{alias}"),"title":"mcp", "rawInput":{"server":"jait_core","tool":"jait_catalog","arguments":null,"args":"{\"path\":\"fixture.txt\"}"}}}),
        json!({"update":{"sessionUpdate":"tool_call_update","toolCallId":"wrapped","status":"completed"}}),
    ];
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = root
        .join(".jait/artifacts/gateway-rust/provider-mcp")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    let expected = internal_driver::call(
        &root,
        &dir,
        json!({"version":1,"calls":[{
            "op":"nativemcp.acpToolNames", "tools":tools, "steps":steps,
        }]}),
        &|| false,
    )
    .unwrap();

    let names = Arc::new(Mutex::new(tools.map(str::to_owned).to_vec()));
    let mut mapper = SessionUpdateMapper::new();
    let current = names.clone();
    mapper.set_mcp_tool_name_resolver(Arc::new(move |server, name| {
        find_registered_mcp_tool_name(&current.lock().unwrap(), server, name)
    }));
    let mut actual = Vec::new();
    for step in steps {
        if let Some(removed) = step["remove"].as_str() {
            names.lock().unwrap().retain(|name| name != removed);
            continue;
        }
        let notice = json!({"sessionId":"provider-session","update":step["update"]});
        for event in mapper
            .map_notification("session", "provider-session", &notice)
            .unwrap()
        {
            match event {
                AcpEvent::Provider(ProviderEvent::ToolStart {
                    call_id,
                    tool,
                    args,
                    ..
                }) => {
                    actual.push(
                        json!({"type":"tool.start","callId":call_id,"tool":tool,"args":args}),
                    );
                }
                AcpEvent::Provider(ProviderEvent::ToolResult {
                    call_id, tool, ok, ..
                }) => {
                    actual.push(json!({"type":"tool.result","callId":call_id,"tool":tool,"ok":ok}));
                }
                _ => {}
            }
        }
    }
    assert_eq!(json!(actual), expected[0]);
    assert_eq!(actual[0]["tool"], registered);
    assert_eq!(actual[0]["args"], a);
    assert_eq!(actual[1]["tool"], alias);
    assert_eq!(actual[2]["tool"], registered);
    assert_eq!(actual[3]["tool"], alias);
    assert_eq!(actual[4]["args"], json!({"path":"fixture.txt"}));
    assert_eq!(actual[5]["tool"], registered);
}
