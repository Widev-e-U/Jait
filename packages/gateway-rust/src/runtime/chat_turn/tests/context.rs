use super::super::request_context::{self, TOO_LARGE, estimate};
use super::*;

fn fit(body: &mut Value, budget: usize, current: usize, synthetic: bool) -> Option<usize> {
    request_context::fit(
        body,
        budget,
        RequestPromptPositions {
            current,
            prior: None,
        },
        synthetic,
        None,
    )
    .map(|positions| positions.current)
}

fn schema(name: &str, size: usize) -> Value {
    json!({"type":"function","function":{"name":name,"description":"x".repeat(size),"parameters":{"type":"object"}}})
}
fn exchange(id: &str, name: &str, content: &str) -> [Value; 2] {
    [
        json!({"role":"assistant","content":"","tool_calls":[call(id,name,"{}")]}),
        json!({"role":"tool","tool_call_id":id,"content":content}),
    ]
}

#[test]
fn request_context_keeps_the_turn_before_background_steering() {
    let mut messages = vec![
        json!({"role":"system","content":"live execution ledger"}),
        json!({"role":"user","content":"obsolete".repeat(2000)}),
        json!({"role":"assistant","content":"old answer"}),
        json!({"role":"user","content":"compare both loans"}),
    ];
    messages.extend(exchange("a", "calculate", "interest saved"));
    messages.push(
        TurnEvent::Steering {
            content: "Background command finished successfully".into(),
            receipt: Value::Null,
        }
        .to_message(),
    );
    let mut body = json!({"messages":messages});
    assert_eq!(fit(&mut body, 256, 3, false), Some(1));
    assert_eq!(&body["messages"].as_array().unwrap()[1..], &messages[3..]);
}

#[test]
fn request_context_shortens_unicode_evidence_without_breaking_a_tool_pair() {
    let mut messages = vec![json!({"role":"user","content":"read fixture"})];
    messages.extend(exchange(
        "a",
        "file_read",
        &format!("start{}end", "🦀".repeat(3000)),
    ));
    messages[2]["evidenceReference"] = json!("fixture-123");
    let mut body = json!({"messages":messages,"tools":[schema("file_read",100)]});
    assert!(fit(&mut body, 800, 0, false).is_some());
    let before = messages[2]["content"].as_str().unwrap();
    let after = body["messages"][2]["content"].as_str().unwrap();
    assert!(
        after.starts_with("start")
            && after.ends_with("end")
            && after.contains("reference=fixture-123")
    );
    assert!(after.encode_utf16().count() <= 2048 && !after.contains('�'));
    assert!(before.len() > after.len());
    assert_eq!(body["tools"].as_array().unwrap().len(), 1);
    assert!(validate_history(body["messages"].as_array().unwrap()).is_ok());
}

#[test]
fn request_context_keeps_discovery_and_recent_tools_in_original_order() {
    let mut messages = vec![json!({"role":"user","content":"read"})];
    messages.extend(exchange("a", "file_read", "ok"));
    let mut body = json!({"messages":messages,"tools":[schema("file_read",64),schema("inactive",64),schema("tools_search",64),schema("context_read",64)]});
    let kept = json!([
        schema("file_read", 64),
        schema("tools_search", 64),
        schema("context_read", 64)
    ]);
    let limit = estimate(&json!({"messages":messages,"tools":kept}));
    assert!(fit(&mut body, limit, 0, false).is_some());
    assert_eq!(body["tools"], kept);
    let tiny = json!([schema("tools_search", 64), schema("context_read", 64)]);
    let limit = estimate(&json!({"messages":messages,"tools":tiny}));
    assert!(fit(&mut body, limit, 0, false).is_some());
    assert_eq!(body["tools"], tiny);
    assert_eq!(estimate(&body), limit);
}

#[test]
fn request_context_preserves_system_request_and_synthetic_text_when_old_rounds_are_removed() {
    let mut messages = vec![
        json!({"role":"system","content":"keep these instructions"}),
        json!({"role":"user","content":"x".repeat(9000)}),
        json!({"role":"assistant","content":"old answer"}),
        json!({"role":"developer","content":"keep developer"}),
        json!({"role":"user","content":"keep original task"}),
        json!({"role":"user","content":"keep restored task"}),
    ];
    messages.extend(exchange("old", "old_tool", &"a".repeat(7000)));
    messages.extend(exchange("new", "last_tool", "recent"));
    let mut body = json!({"messages":messages,"tools":[schema("big",2500)]});
    assert!(fit(&mut body, 128, 5, true).is_some());
    assert!(body.get("tools").is_none());
    assert_eq!(
        body["messages"],
        json!([
            messages[0],
            messages[3],
            messages[4],
            messages[5],
            messages[8],
            messages[9]
        ])
    );
    assert!(validate_history(body["messages"].as_array().unwrap()).is_ok());
    let mut checkpoint = json!({"messages":[{"role":"system","content":format!(" [conversation-summary] {}","ü".repeat(6000))},
        {"role":"user","content":"keep"}]});
    assert!(fit(&mut checkpoint, 110, 1, false).is_some());
    assert!(
        checkpoint["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("checkpoint shortened")
    );
    let mut oversized = json!({"messages":[{"role":"system","content":"trusted".repeat(300)},{"role":"user","content":"keep"}]});
    assert!(fit(&mut oversized, 140, 1, false).is_none());
}

#[test]
fn request_context_keeps_the_real_task_when_the_user_asks_to_continue() {
    let mut body = json!({"messages":[
        {"role":"user","content":"check the migration gate"},
        {"role":"assistant","content":"obsolete".repeat(2000)},
        {"role":"user","content":"yes please..."},
        {"role":"user","content":"  KEEP \u{feff} going?!"}
    ]});
    assert!(fit(&mut body, 128, 3, false).is_some());
    assert_eq!(body["messages"].as_array().unwrap().len(), 2);
    assert_eq!(body["messages"][0]["content"], "check the migration gate");
    assert_eq!(body["messages"][1]["content"], "  KEEP \u{feff} going?!");
}

#[test]
fn request_context_keeps_and_reindexes_the_source_backed_prior_prompt() {
    let latest = json!({"role":"user","content":"Correction: preserve file names"});
    let current = json!({"role":"user","content":"Export the full inventory"});
    let messages = json!([
        {"role":"user","content":"Old task"},
        {"role":"assistant","content":"old details".repeat(1500)},
        latest,
        {"role":"assistant","content":"Acknowledged"},
        current
    ]);
    let mut body = json!({"messages":messages});
    let positions = RequestPromptPositions {
        current: 4,
        prior: Some(2),
    };
    let projected = request_context::fit(&mut body, 100, positions, false, None).unwrap();
    assert_eq!(projected.current, 1);
    assert_eq!(projected.prior, Some(0));
    assert_eq!(body["messages"], json!([latest, current]));

    let mut body = json!({"messages":messages});
    assert!(request_context::fit(&mut body, 12, positions, false, None).is_none());
}

struct RejectingModel {
    requests: Mutex<Vec<Value>>,
    reject: usize,
    limit: usize,
    tool_after_retry: bool,
}
impl TurnProvider for RejectingModel {
    fn input_token_budget(&self) -> usize {
        self.limit
    }
    fn stream<'a>(
        &'a self,
        body: Value,
        _: &'a ProcessCancellation,
        _: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        let mut requests = self.requests.lock().unwrap();
        requests.push(body);
        let index = requests.len();
        let reply = if index <= self.reject {
            Err(StreamFailure::ContextTooLarge {
                status: 400,
                message: String::new(),
                window: None,
                input: None,
            })
        } else if self.tool_after_retry && index == self.reject + 1 {
            Ok(reply(vec![call(
                "unknown",
                "file_read",
                r#"{"path":"private"}"#,
            )]))
        } else {
            Ok(reply(vec![]))
        };
        Box::pin(async move { reply })
    }
}

#[tokio::test]
async fn request_context_rejects_an_omitted_tool_even_when_it_was_in_the_original_menu() {
    let tools = Tools::new(ToolResult::message(true, "unexpected"));
    let store = Store::default();
    let provider = RejectingModel {
        requests: Mutex::default(),
        reject: 1,
        limit: usize::MAX,
        tool_after_retry: true,
    };
    let mut cfg = config();
    cfg.tools[0].description = "x".repeat(2000);
    cfg.tools.push(TurnTool {
        compatibility_only: false,
        name: "tools.search".into(),
        description: "discover".into(),
        parameters: std::borrow::Cow::Owned(json!({"type":"object"})),
    });
    let result = TurnCoordinator {
        config: cfg,
        provider: &provider,
        tools: &tools,
        persistence: &store,
    }
    .run(vec![], "check".into(), &context(), sink())
    .await
    .unwrap();
    assert_eq!(result.rounds, 2);
    assert!(tools.calls.lock().unwrap().is_empty());
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0]["tools"].as_array().unwrap().len(), 2);
    assert_eq!(requests[1]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(requests[1]["tools"][0]["function"]["name"], "tools_search");
    assert!(
        requests[2]["messages"]
            .to_string()
            .contains("not advertised")
    );
    assert!(
        store
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e,TurnEvent::Tool{result,..} if !result.ok))
    );
}
#[tokio::test]
async fn request_context_never_sends_an_unfit_user_message_or_retries_indefinitely() {
    let tools = Tools::new(ToolResult::message(true, "unexpected"));
    for (limit, reject, expected) in [(1, 0, 0), (usize::MAX, 10, 4)] {
        let store = Store::default();
        let provider = RejectingModel {
            requests: Mutex::default(),
            reject,
            limit,
            tool_after_retry: false,
        };
        let mut cfg = config();
        cfg.tools = (0..12)
            .map(|i| TurnTool {
                compatibility_only: false,
                name: format!("t{i}"),
                description: "fixture".repeat(80),
                parameters: std::borrow::Cow::Owned(json!({"type":"object"})),
            })
            .collect();
        let result = TurnCoordinator {
            config: cfg,
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "unchanged".into(), &context(), sink())
        .await;
        assert_eq!(result.unwrap_err(), TurnError::SettingRejected(TOO_LARGE));
        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests.len(), expected);
        assert!(
            requests
                .windows(2)
                .all(|p| estimate(&p[1]) < estimate(&p[0]))
        );
        assert!(
            requests
                .iter()
                .all(|body| body["messages"][0]["content"] == "unchanged")
        );
    }
}
