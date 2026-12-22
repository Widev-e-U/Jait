//! Synthetic tool calls exercise the same turn state machine as an HTTP chat.
use super::super::work_ledger::WorkLedger;
use super::*;
use crate::services::background_command_monitor::ExecutionSnapshot;

fn running(output: &str) -> ExecutionSnapshot {
    ExecutionSnapshot {
        terminal_id: "term-a".into(),
        execution_id: "exec-a".into(),
        status: "running".into(),
        exit_code: None,
        duration_ms: 2.0,
        output: output.into(),
    }
}
fn ok(data: Value) -> ToolResult {
    ToolResult {
        ok: true,
        message: "ok".into(),
        data: Some(data),
    }
}
fn start() -> ToolResult {
    ok(
        json!({"terminalId":"term-a","executionId":"exec-a","isBackground":true,"exitCode":null,"output":"secret-output"}),
    )
}
fn ready() -> Value {
    json!([{"id":1,"title":"Inspect fixture","status":"in-progress"},{"id":2,"title":"Done already","status":"completed"}])
}
#[test]
fn work_ledger_tracks_only_trusted_execution_ids_and_consumes_settlements_once() {
    let mut ledger = WorkLedger::default();
    let command = json!({"command":"printf secret-command"});
    ledger.set_todos(ready().as_array().unwrap());
    ledger.record("mcp.untrusted", &command, &start(), 1);
    ledger.record(
        "terminal.run",
        &command,
        &ok(json!({"terminalId":"t","executionId":"e","exitCode":0})),
        1,
    );
    assert!(ledger.render(1).is_none());
    ledger.refresh(vec![running("private-output")], 1);
    assert!(!ledger.defer(), "a previous turn cannot block the answer");
    ledger.record("terminal.run", &command, &start(), 2);
    assert!(ledger.defer());
    assert!(ledger.redundant("terminal.run", &command).is_some());
    assert!(
        ledger
            .redundant("terminal.run", &json!({"command":"other"}))
            .is_none()
    );
    let prompt = ledger.render(2).unwrap();
    for word in [
        "BLOCKED",
        "terminal term-a",
        "execution exec-a",
        "READY",
        "Inspect fixture",
        "deferred",
    ] {
        assert!(prompt.contains(word), "{prompt}");
    }
    for word in [
        "secret-command",
        "secret-output",
        "private-output",
        "Done already",
    ] {
        assert!(!prompt.contains(word));
    }
    assert!(
        ledger
            .render(5)
            .unwrap()
            .contains("no new output for 3 rounds")
    );
    let ended = ExecutionSnapshot {
        status: "completed".into(),
        exit_code: Some(0.),
        ..running("private result")
    };
    ledger.refresh(vec![ended.clone()], 6);
    assert!(!ledger.defer());
    assert!(ledger.redundant("terminal.run", &command).is_none());
    let once = ledger.render(6).unwrap();
    assert!(
        once.contains("SETTLED") && once.contains("exit 0") && !once.contains("private result")
    );
    ledger.refresh(vec![ended], 7);
    assert!(ledger.render(7).is_none());
    ledger.record(
        "terminal.execution",
        &json!({"terminalId":"term-a","executionId":"exec-a","action":"inspect"}),
        &ok(
            json!({"terminalId":"term-a","executionId":"exec-a","status":"completed","exitCode":0}),
        ),
        8,
    );
    assert!(
        ledger.render(8).is_none(),
        "a later inspect cannot announce the same settlement again"
    );
}
#[test]
fn work_ledger_reports_two_settlements_in_start_order_and_leaves_prior_work_running() {
    let mut ledger = WorkLedger::default();
    ledger.set_todos(ready().as_array().unwrap());
    let prior = ExecutionSnapshot {
        terminal_id: "term-paired".into(),
        execution_id: "exec-prior".into(),
        ..running("")
    };
    ledger.refresh(vec![prior.clone()], 1);
    assert!(!ledger.defer());

    for (terminal, execution, command) in [
        ("term-a", "exec-a", "printf alpha"),
        ("term-b", "exec-b", "printf beta"),
    ] {
        ledger.record(
            "terminal.run",
            &json!({"command": command}),
            &ok(json!({"terminalId": terminal, "executionId": execution, "yielded": true})),
            2,
        );
    }
    let pending = ledger.render(2).unwrap();
    assert!(pending.contains("BLOCKED terminal term-a, execution exec-a"));
    assert!(pending.contains("BLOCKED terminal term-b, execution exec-b"));

    let first = ExecutionSnapshot {
        status: "completed".into(),
        exit_code: Some(0.),
        ..running("")
    };
    let second = ExecutionSnapshot {
        terminal_id: "term-b".into(),
        execution_id: "exec-b".into(),
        status: "failed".into(),
        exit_code: Some(7.),
        ..running("")
    };
    let snapshots = vec![prior, second, first];
    ledger.refresh(snapshots.clone(), 3);
    assert!(!ledger.defer());
    let notice = ledger.render(3).unwrap();
    assert_eq!(
        notice
            .lines()
            .filter(|line| line.starts_with("SETTLED"))
            .collect::<Vec<_>>(),
        [
            "SETTLED terminal term-a, execution exec-a, completed, exit 0",
            "SETTLED terminal term-b, execution exec-b, failed, exit 7",
        ]
    );
    assert!(notice.contains("BLOCKED terminal term-paired, execution exec-prior"));

    ledger.refresh(snapshots, 4);
    let next = ledger.render(4).unwrap();
    assert!(next.contains("BLOCKED terminal term-paired, execution exec-prior"));
    assert!(!next.contains("SETTLED"));
}

#[test]
fn work_ledger_skips_unchanged_polls_but_never_cancellation_and_rearms_after_edits() {
    let mut ledger = WorkLedger::default();
    ledger.refresh(vec![running("a")], 1);
    let inspect = json!({"terminalId":"term-a","executionId":"exec-a","action":"inspect"});
    let poll =
        ok(json!({"terminalId":"term-a","executionId":"exec-a","status":"running","output":"a"}));
    for n in 1..=2 {
        assert!(ledger.redundant("terminal.execution", &inspect).is_none());
        ledger.record("terminal.execution", &inspect, &poll, n);
    }
    assert!(ledger.redundant("terminal.execution", &inspect).is_some());
    let mut cancel = inspect.clone();
    cancel["action"] = json!("cancel");
    assert!(ledger.redundant("terminal.execution", &cancel).is_none());
    ledger.record(
        "file.write",
        &json!({}),
        &ToolResult::message(false, "denied"),
        2,
    );
    assert!(ledger.redundant("terminal.execution", &inspect).is_some());
    ledger.record(
        "file.patch",
        &json!({}),
        &ToolResult::message(true, "saved"),
        3,
    );
    assert!(ledger.redundant("terminal.execution", &inspect).is_none());
    for i in 3..=4 {
        ledger.record("terminal.execution", &inspect, &poll, i);
    }
    assert!(ledger.redundant("terminal.execution", &inspect).is_some());
    ledger.refresh(vec![running("ab")], 5);
    assert!(ledger.redundant("terminal.execution", &inspect).is_none());
    assert!(!ledger.render(5).unwrap().contains("no new output"));
}
#[test]
fn work_ledger_bounds_deferrals_and_updates_completed_todos() {
    let mut ledger = WorkLedger::default();
    ledger.record("terminal.run", &json!({"command":"fixture"}), &start(), 1);
    assert!(!ledger.defer());
    ledger.record("todo", &json!({}), &ok(json!({"items":ready()})), 1);
    assert!(ledger.defer());
    ledger.record("todo", &json!({}), &ok(json!({"items":[]})), 2);
    assert!(!ledger.defer());
    ledger.set_todos(ready().as_array().unwrap());
    assert!(ledger.defer());
    assert!(ledger.defer());
    assert!(!ledger.defer());
}

fn ledger_config() -> TurnConfig {
    let mut c = config();
    c.tools.extend(
        ["todo", "terminal.run", "terminal.execution"].map(|name| TurnTool {
            compatibility_only: false,
            name: name.into(),
            description: name.into(),
            parameters: std::borrow::Cow::Owned(json!({"type":"object"})),
        }),
    );
    c.rounds = TurnRounds::Bounded(6);
    c
}

#[tokio::test]
async fn work_ledger_coordinator_defers_text_and_does_not_repeat_a_yielded_command() {
    let store = Store::default();
    let tools = Tools::new(start());
    let command = r#"{"command":"fixture"}"#;
    let provider = Provider::new(vec![
        reply(vec![call("one", "terminal_run", command)]),
        reply(vec![]),
        reply(vec![call("duplicate", "terminal_run", command)]),
        reply(vec![]),
        reply(vec![]),
        reply(vec![]),
    ]);
    let frames = Arc::new(Mutex::new(Vec::new()));
    let out = frames.clone();
    let sink: EventSink = Arc::new(move |event| {
        out.lock().unwrap().push(event);
        Box::pin(async { Ok(()) })
    });
    let config = ledger_config();
    let result = TurnCoordinator {
        config,
        provider: &provider,
        tools: &tools,
        persistence: &store,
    }
    .run_with_skill_card(
        TurnHistory::new(vec![]),
        TurnEvent::User {
            content: "check".into(),
        },
        &context(),
        sink,
        TurnInputs {
            todos: ready().as_array().unwrap(),
            ..TurnInputs::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(result.rounds, 6);
    assert_eq!(tools.calls.lock().unwrap().len(), 1);
    let events = store.events.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|v| matches!(v,TurnEvent::Assistant{tool_calls,..} if tool_calls.is_empty()))
            .count(),
        1
    );
    assert!(events.iter().any(|e|matches!(e,TurnEvent::Tool{tool_call_id,result,..} if tool_call_id=="duplicate"&&!result.ok&&result.message.contains("Skipped duplicate"))));
    assert_eq!(
        frames
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event["type"] == "content_rollback")
            .count(),
        3
    );
    for request in &provider.requests.lock().unwrap()[1..] {
        assert_eq!(
            request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| m["role"] == "system"
                    && m["content"].as_str().unwrap().contains("[WORK LEDGER]"))
                .count(),
            1
        );
    }
}
#[tokio::test]
async fn work_ledger_coordinator_returns_cancel_results_after_filtered_polls() {
    let store = Store::default();
    let poll = r#"{"terminalId":"term-a","executionId":"exec-a","action":"inspect"}"#;
    let cancel = r#"{"terminalId":"term-a","executionId":"exec-a","action":"cancel"}"#;
    let tools = Tools::new(ok(
        json!({"terminalId":"term-a","executionId":"exec-a","status":"running","output":"same"}),
    ));
    let provider = Provider::new(vec![
        reply(vec![
            call("a", "terminal_execution", poll),
            call("b", "terminal_execution", poll),
        ]),
        reply(vec![
            call("c", "terminal_execution", poll),
            call("d", "terminal_execution", poll),
        ]),
        reply(vec![call("e", "terminal_execution", cancel)]),
        reply(vec![]),
    ]);
    TurnCoordinator {
        config: ledger_config(),
        provider: &provider,
        tools: &tools,
        persistence: &store,
    }
    .run(vec![], "check".into(), &context(), sink())
    .await
    .unwrap();
    let calls = tools.calls.lock().unwrap();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls.last().unwrap().1["action"], "cancel");
    let events = store.events.lock().unwrap();
    assert!(events.iter().any(
        |e| matches!(e,TurnEvent::Tool{tool_call_id,result,..} if tool_call_id=="d"&&!result.ok)
    ));
    assert!(events.iter().any(
        |e| matches!(e,TurnEvent::Tool{tool_call_id,result,..} if tool_call_id=="e"&&result.ok)
    ));
}
