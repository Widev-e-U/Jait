use super::*;
use crate::routes::mcp_server::{
    self, McpRoutes, McpToolContext, McpToolDescriptor, McpToolOutcome, McpToolSource,
};
use axum::{body::Body, http::Request};
use tower::ServiceExt;

fn project_search() -> (Vec<TurnTool>, Arc<ConsentAwareExecutor>) {
    crate::runtime::chat_tools::project_tools_with_policy(
        "owner",
        "session",
        Default::default(),
        None,
        HashSet::from(["file.read".into()]),
    )
    .unwrap()
}

#[test]
fn batch_search_activates_only_authorized_definitions_once() {
    let mut cfg = config();
    let mut second = cfg.tools[0].clone();
    second.name = "file.stat".into();
    cfg.tools.push(second);
    let available = cfg.tools().unwrap();
    let mut schemas = Vec::new();
    let result = ToolResult {
        ok: true,
        message: String::new(),
        data: Some(json!({
            "results":[
                {"query":"read","names":["file.read","unknown.tool"]},
                {"query":"stat","names":["file.stat","file.read"]}
            ],
            "matches":[
                {"name":"file.read","parameters":{"untrusted":true}},
                {"name":"unknown.tool"},
                {"name":"file.stat"}
            ]
        })),
    };
    for _ in 0..2 {
        activate_discovered_tools(&mut schemas, &available, "tools.search", &result);
    }
    assert_eq!(
        wire_tool_names(&schemas).collect::<Vec<_>>(),
        ["file_read", "file_stat"]
    );
    assert_eq!(
        schemas[0]["function"]["parameters"],
        json!({"type":"object"})
    );
}

#[tokio::test]
async fn batch_search_keeps_authorized_tools_in_a_bounded_native_turn() {
    let (tools, executor) = project_search();
    let args = json!({"queries":["file.stat","file.list","file.stat"],"limitPerQuery":1});
    let full = TurnTools::execute(executor.as_ref(), "tools.search", &args, &context())
        .await
        .unwrap();
    assert!(full.ok, "{}", full.message);
    let data = full.data.as_ref().unwrap();
    assert_eq!(data["results"][0]["names"], json!(["file.stat"]));
    assert_eq!(data["results"][1]["names"], json!(["file.list"]));
    assert_eq!(data["results"][2], data["results"][0]);
    assert_eq!(data["matches"].as_array().unwrap().len(), 2);
    assert!(data["matches"][0]["parameters"].is_object());
    let size = json_encoded_len(&full).unwrap();
    assert_eq!(
        bounded_tool_result("tools.search", full.clone(), size),
        full
    );
    let rejected = bounded_tool_result("tools.search", full, 256);
    assert!(!rejected.ok && rejected.data.is_none());
    assert!(rejected.message.contains("limitPerQuery"));

    let mut cfg = config();
    cfg.tools = tools;
    cfg.initial_tool_names = Some(HashSet::from(["tools.search".into()]));
    cfg.max_tool_result_bytes = size - 1;
    let provider = Provider::new(vec![
        reply(vec![call("search", "tools_search", &args.to_string())]),
        reply(vec![]),
    ]);
    let store = Store::default();
    TurnCoordinator {
        config: cfg,
        provider: &provider,
        tools: executor.as_ref(),
        persistence: &store,
    }
    .run(vec![], "Find file tools".into(), &context(), sink())
    .await
    .unwrap();

    let requests = provider.requests.lock().unwrap();
    let names = |index: usize| {
        wire_tool_names(requests[index]["tools"].as_array().unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(names(0), ["tools_search"]);
    assert_eq!(names(1), ["tools_search", "file_stat", "file_list"]);
    let stored = store.events.lock().unwrap();
    let TurnEvent::Tool { result, .. } = &stored[2] else {
        panic!("missing discovery result");
    };
    assert!(result.ok && json_encoded_len(result).unwrap() < size);
    let data = result.data.as_ref().unwrap();
    assert_eq!(data["results"].as_array().unwrap().len(), 3);
    assert!(data["matches"][0].get("parameters").is_none());
}

// Exercise the HTTP handler and the registered executor without a listener
// or a second gateway. The test session only exposes the search entry point.
struct ProjectSearch {
    tool: McpToolDescriptor,
    executor: Arc<ConsentAwareExecutor>,
}

impl McpToolSource for ProjectSearch {
    fn list(&self) -> Vec<McpToolDescriptor> {
        vec![self.tool.clone()]
    }

    fn get(&self, name: &str) -> Option<McpToolDescriptor> {
        (name == self.tool.name).then(|| self.tool.clone())
    }

    fn execute<'a>(
        &'a self,
        name: &'a str,
        args: Value,
        ctx: McpToolContext,
    ) -> BoxFuture<'a, Result<McpToolOutcome, String>> {
        Box::pin(async move {
            let mut session = context();
            session.origin = ExecutionOrigin::Mcp;
            assert_eq!(ctx.session_id.as_deref(), Some(session.session_id.as_str()));
            let output = TurnTools::execute(self.executor.as_ref(), name, &args, &session).await?;
            Ok(McpToolOutcome {
                ok: output.ok,
                ..McpToolOutcome::text(serde_json::to_string(&output).unwrap())
            })
        })
    }
}

#[tokio::test]
async fn batch_search_over_in_memory_mcp_preserves_scope_and_single_queries() {
    let (_, executor) = project_search();
    let definition = crate::runtime::channels_mount::project_mcp_tool_definitions()
        .unwrap()
        .find(|tool| tool["name"] == "tools.search")
        .unwrap();
    let tool = McpToolDescriptor::from_registry_entry(
        "tools.search",
        "Search",
        definition["description"].as_str().unwrap(),
        definition["parameters"].clone(),
        "read",
        "meta",
        true,
    );
    let app =
        mcp_server::router(McpRoutes::new().with_tools(Arc::new(ProjectSearch { tool, executor })));
    let post = async |method: &str, params: Value| {
        let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let request = Request::post("/mcp?toolSet=core")
            .header("content-type", "application/json")
            .header("x-jait-session-id", "session")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let mut reply: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(reply.get("error").is_none(), "{reply}");
        reply["result"].take()
    };
    let advertised = post("tools/list", json!({})).await;
    let entry = &advertised["tools"][0];
    assert_eq!(entry["name"], "tools_search");
    let schema = &entry["inputSchema"];
    assert_eq!(schema["properties"]["queries"]["items"]["type"], "string");
    assert_eq!(schema["properties"]["limitPerQuery"]["type"], "integer");
    assert_eq!(schema["required"], json!([]));
    let search = async |args: Value| {
        let result = post(
            "tools/call",
            json!({"name":"tools_search","arguments":args}),
        )
        .await;
        let output: ToolResult =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["isError"], !output.ok);
        output
    };
    let args =
        json!({"queries":["file.stat","file.list","file.read","file.stat"],"limitPerQuery":1});
    let batch = search(args).await;
    assert!(batch.ok, "{}", batch.message);
    let data = batch.data.unwrap();
    let single = search(json!({"query":"file.stat","limit":1}))
        .await
        .data
        .unwrap();
    assert!(single.get("results").is_none());
    assert_eq!(single["matches"][0], data["matches"][0]);
    assert_eq!(data["results"][0]["names"], json!(["file.stat"]));
    assert_eq!(data["results"][1]["names"], json!(["file.list"]));
    assert_eq!(data["results"][0], data["results"][3]);
    let names = data["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names.iter().filter(|&&name| name == "file.stat").count(), 1);
    assert!(!names.contains(&"file.read"));
    for group in data["results"].as_array().unwrap() {
        for name in group["names"].as_array().unwrap() {
            assert!(names.contains(&name.as_str().unwrap()));
        }
    }
    let invalid = search(json!({"query":"file", "queries":["file.stat"]})).await;
    assert!(!invalid.ok && invalid.message.contains("Do not mix"));
    // The gateway may attach navigation links even to a rejected request.
    if let Some(data) = invalid.data {
        assert!(data.get("matches").is_none());
        assert!(data.get("results").is_none());
    }
}
