use super::*;
use std::{cell::RefCell, rc::Rc};

fn registry() -> ToolRegistry<()> {
    let mut registry = ToolRegistry::new(Rc::new(String::new));
    for name in [
        "codegraph.path",
        "codegraph.query",
        "codegraph.status",
        "codegraph.index",
        "user.ask",
        "context.read",
        "jait.terminal",
        "terminal.execution",
        "hidden.core",
        "owner.private",
    ] {
        let mut tool = json!({
            "name":name, "description":format!("Find {name}"),
            "parameters":{"type":"object","properties":{"target":{"type":"string"}}},
        });
        if name == "hidden.core" {
            tool["tier"] = json!("core");
        }
        if name == "owner.private" {
            tool["source"] = json!("utcp");
            tool["sourceMetadata"] = json!({"kind":"utcp","ownerId":"owner"});
        }
        registry.register(
            tool,
            Rc::new(|_, _, _| panic!("discovery must never invoke tools")),
        );
    }
    registry
}

fn names(data: &Value) -> Vec<&str> {
    data["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["name"].as_str().unwrap())
        .collect()
}

#[test]
fn five_searches_keep_independent_rankings_and_share_definitions() {
    let registry = registry();
    let run = |input| {
        let output = search_registered(&registry, &HashSet::new(), &input, true, Some("owner"));
        assert_eq!(output.ok, true, "{output:?}");
        output.data.unwrap()
    };
    let queries = [
        "codegraph.path",
        "user.ask",
        "context.read",
        "jait.terminal",
        "terminal shell command run on project owner isBackground yieldTimeMs",
    ];
    let data = run(json!({"queries":queries, "limitPerQuery":4}));
    assert_eq!(data["results"].as_array().unwrap().len(), queries.len());
    let mut shared = Vec::new();
    for (i, query) in queries.into_iter().enumerate() {
        let single = run(json!({"query":query,"limit":4}));
        assert!(single.get("results").is_none());
        assert_eq!(
            data["results"][i],
            json!({"query":query,"names":names(&single)})
        );
        for hit in single["matches"].as_array().unwrap() {
            if !shared
                .iter()
                .any(|entry: &Value| entry["name"] == hit["name"])
            {
                shared.push(hit.clone());
            }
        }
    }
    assert_eq!(data["matches"], json!(shared));
    assert_eq!(data["results"][0]["names"][0], "codegraph.path");
    assert_eq!(data["results"][1]["names"][0], "user.ask");
    assert_eq!(
        names(&data)
            .iter()
            .filter(|&&n| n == "jait.terminal")
            .count(),
        1
    );
    assert_eq!(data["matches"][0]["openai_name"], "codegraph_path");
    assert_eq!(
        data["matches"][0]["parameters"]["properties"]["target"]["type"],
        "string"
    );
    let single = run(json!({"query":"codegraph"}));
    assert_eq!(names(&single).len(), 3);
    assert_eq!(
        run(json!({"queries":["codegraph"]}))["matches"],
        single["matches"]
    );
    assert_eq!(
        names(&run(json!({"query":"codegraph","limit":1.9}))).len(),
        1
    );
    assert_eq!(run(json!({"query":""})), json!({"matches":[]}));
}

#[test]
fn groups_keep_misses_and_obey_all_visibility_filters() {
    let registry = registry();
    let disabled = HashSet::from(["codegraph.path".to_owned()]);
    let input = json!({"queries":["codegraph.path","owner.private","hidden.core","zzzzzzzz"],
        "limitPerQuery":5, "userId":"owner"});
    for mcp in [false, true] {
        for user in [Some("owner"), Some("other"), None] {
            let data = search_registered(&registry, &disabled, &input, mcp, user)
                .data
                .unwrap();
            let visible = names(&data);
            assert!(!visible.contains(&"codegraph.path"));
            assert_eq!(visible.contains(&"owner.private"), user == Some("owner"));
            assert_eq!(visible.contains(&"hidden.core"), !mcp);
            for group in data["results"].as_array().unwrap() {
                for name in group["names"].as_array().unwrap() {
                    assert!(visible.contains(&name.as_str().unwrap()));
                }
            }
            assert_eq!(data["results"][3], json!({"query":"zzzzzzzz","names":[]}));
        }
    }
    let empty = search_registered(
        &registry,
        &disabled,
        &json!({"queries":["zzz","qqqq"]}),
        true,
        None,
    );
    assert_eq!(empty.ok, true);
    assert_eq!(
        empty.data.unwrap(),
        json!({
            "results":[{"query":"zzz","names":[]},{"query":"qqqq","names":[]}], "matches":[]
        })
    );
}

#[derive(Default)]
struct RecordingRegistry {
    queries: RefCell<Vec<String>>,
}

impl DiscoveryRegistry for RecordingRegistry {
    fn list_for_mcp(&self) -> Vec<Value> {
        vec![json!({"name":"visible.tool"})]
    }
    fn list_info(&self) -> Vec<Value> {
        panic!("MCP requests must use their filtered catalog")
    }
    fn rank<'a>(
        &'a self,
        query: &'a str,
        candidates: Option<Vec<Value>>,
        limit: f64,
        keys: Option<&'a Value>,
    ) -> LocalBoxFuture<'a, Result<Vec<DiscoveryMatch>, HostError>> {
        assert_eq!(candidates, Some(self.list_for_mcp()));
        assert_eq!(limit, 3.0);
        assert_eq!(keys, Some(&json!({"fixture":true})));
        self.queries.borrow_mut().push(query.to_owned());
        Box::pin(async move {
            if query == "fail" {
                return Err(HostError::Error("rank failed".into()));
            }
            Ok(vec![DiscoveryMatch {
                tool: json!({"name":"visible.tool","parameters":{"type":"object"}}),
                score: 2.7189,
                matched_terms: vec![query.into()],
            }])
        })
    }
}

#[tokio::test]
async fn async_search_ranks_each_distinct_query_once_and_propagates_errors() {
    let registry = RecordingRegistry::default();
    let ctx = json!({"requestedBy":"mcp-client","apiKeys":{"fixture":true}});
    let data = search(&registry, &json!({"queries":["one","two","one"]}), &ctx)
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(*registry.queries.borrow(), ["one", "two"]);
    assert_eq!(data["results"][0], data["results"][2]);
    assert_eq!(
        data["results"][1],
        json!({"query":"two","names":["visible.tool"]})
    );
    assert_eq!(names(&data), ["visible.tool"]);
    assert_eq!(data["matches"][0]["score"], 2.72);
    assert_eq!(data["matches"][0]["matched_terms"], json!(["one"]));
    let err = search(&registry, &json!({"queries":["fail","skip"]}), &ctx)
        .await
        .unwrap_err();
    assert_eq!(err, HostError::Error("rank failed".into()));
    assert_eq!(*registry.queries.borrow(), ["one", "two", "fail"]);
}

#[tokio::test]
async fn invalid_input_fails_before_discovery_and_boundary_batches_fit() {
    let registry = RecordingRegistry::default();
    for input in [
        json!({}),
        json!({"query":false}),
        json!({"queries":"tool"}),
        json!({"queries":[]}),
        json!({"query":"one","queries":["two"]}),
        json!({"query":"one","limitPerQuery":1}),
        json!({"queries":["one"],"limit":1}),
        json!({"queries":["one"," \t "]}),
        json!({"queries":["one",2]}),
        json!({"queries":[null]}),
        json!({"queries":["x".repeat(513)]}),
        json!({"queries":vec!["x";9]}),
        json!({"queries":["one"],"limitPerQuery":0}),
        json!({"queries":["one"],"limitPerQuery":1.5}),
        json!({"queries":["one"],"limitPerQuery":21}),
        json!({"queries":vec!["x";8],"limitPerQuery":6}),
    ] {
        let result = search(&registry, &input, &json!({})).await.unwrap();
        assert_eq!(result.ok, false, "{input}");
        assert!(result.data.is_none() && !result.message.0.is_empty());
    }
    assert!(registry.queries.borrow().is_empty());
    for input in [
        json!({"queries":vec!["x";8],"limitPerQuery":5}),
        json!({"queries":["x".repeat(512),"y"],"limitPerQuery":20}),
    ] {
        assert!(SearchRequest::parse(&input).is_ok());
    }
}
