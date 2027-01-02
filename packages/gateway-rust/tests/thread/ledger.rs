//! The first model answer tries to stop after the terminal yields. The
//! coordinator must roll that answer back, finish a local read, and handle
//! the terminal completion once. No external model or account is used.
use super::*;

pub(super) fn answer(messages: &[Value]) -> Option<Value> {
    let last = messages.last()?;
    let task = |state: &str| json!({"todoList":[{"id":1,"title":"Read the existing note","status":state}]});
    let pair = |left: Value, right: Value| {
        let mut event = left;
        let mut second = right["choices"][0]["delta"]["tool_calls"][0].clone();
        second["index"] = json!(1);
        event["choices"][0]["delta"]["tool_calls"]
            .as_array_mut()
            .unwrap()
            .push(second);
        event
    };
    if last["role"] == "user" && last["content"] == "coordinate a yielding command" {
        return Some(pair(
            tool_call_for("ledger-todo", "todo", task("in-progress")),
            tool_call_for(
                "ledger-terminal",
                "terminal_run",
                json!({
                    "command":"while [ ! -f ledger-release ]; do sleep 0.1; done; printf 'ledger-exit-%s\\n' 42",
                    "yieldMs":100,"timeoutMs":30000
                }),
            ),
        ));
    }
    if last["role"] != "tool" {
        return None;
    }
    match last["tool_call_id"].as_str()? {
        "ledger-terminal" => {
            if messages.iter().any(|m| {
                m["role"] == "system"
                    && m["content"]
                        .as_str()
                        .is_some_and(|s| s.contains("previous answer was deferred"))
            }) {
                Some(pair(
                    tool_call_for(
                        "ledger-read",
                        "file_read",
                        json!({"path":"thread-note.txt"}),
                    ),
                    tool_call_for("ledger-finish", "todo", task("completed")),
                ))
            } else {
                Some(text_event("Premature wait answer."))
            }
        }
        "ledger-finish" => Some(text_event("Independent read finished.")),
        _ => None,
    }
}

#[tokio::test]
async fn work_ledger_runs_ready_steps_while_a_real_terminal_waits_then_resumes_once() {
    assert_terminal_followup(false).await;
}

#[cfg(unix)]
#[tokio::test]
async fn redeploy_delivers_the_terminal_that_exits_during_gateway_shutdown_once() {
    assert_terminal_followup(true).await;
}

async fn assert_terminal_followup(redeploy: bool) {
    let model = Model::default();
    let (model_base, model_task) = serve_model(model.clone()).await;
    #[allow(unused_mut)]
    let mut gateway = Gateway::start();
    let client = client();
    let base = &gateway.base;
    let owner = register(&client, base).await;
    configure_model(&client, base, &owner, &model_base).await;
    let session = new_chat_session(&client, base, &owner, &gateway.directory).await;
    // Both live and recovered follow-ups require the chat's own saved choice.
    let (status, saved) = send_json(
        client
            .patch(format!("{base}/api/sessions/{session}/state"))
            .bearer_auth(&owner)
            .json(&json!({"chat.provider":"jait","chat.cliModels":{"jait":"saved-chat-model"}})),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    let mut ws = WsClient::connect(base, &owner).await;
    let ((status, events), ()) = tokio::join!(
        chat_send(
            &client,
            base,
            &owner,
            &session,
            "coordinate a yielding command"
        ),
        async {
            let required = ws.until("consent.required", WAIT).await.unwrap();
            assert_eq!(
                required["payload"]["toolName"], "terminal.run",
                "{required}"
            );
            let id = required["payload"]["id"].as_str().unwrap();
            let (status, response) = post_json(
                &client,
                base,
                &owner,
                &format!("/api/consent/{id}/approve"),
                json!({}),
            )
            .await;
            assert_eq!(status, 200, "{response}");
        }
    );
    drop(ws);
    if !redeploy {
        std::fs::write(gateway.directory.join("ledger-release"), "done").unwrap();
    }
    assert_eq!(status, 200, "{events:?}");
    let frames = events
        .iter()
        .filter(|v| v["type"] == "todo_list")
        .map(|v| v["items"][0]["status"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        frames,
        [json!("in-progress"), json!("completed")],
        "{events:?}"
    );
    let started = events
        .iter()
        .filter(|v| v["type"] == "tool_start" && v["tool"] == "terminal.run")
        .count();
    assert_eq!(started, 1);
    let response = events
        .iter()
        .find(|v| v["type"] == "tool_result" && v["tool"] == "terminal.run")
        .unwrap();
    assert_eq!(response["data"]["isBackground"], true, "{response}");
    let id = response["data"]["executionId"].as_str().unwrap();
    let rollback = events
        .iter()
        .position(|v| v["type"] == "content_rollback")
        .unwrap();
    let read = events
        .iter()
        .position(|v| v["type"] == "tool_result" && v["tool"] == "file.read" && v["ok"] == true)
        .unwrap();
    assert!(read > rollback);
    assert!(
        events
            .iter()
            .any(|v| v["type"] == "token" && v["content"] == "Independent read finished.")
    );
    #[cfg(unix)]
    if redeploy {
        // The chat has returned its final frame. Closing the terminal during
        // shutdown delivers its receipt after the in-memory dispatcher stops.
        assert_eq!(events.last().unwrap()["type"], "done");
        // SAFETY: this test owns the unreaped gateway child.
        assert_eq!(
            unsafe { libc::kill(gateway.child.id() as i32, libc::SIGTERM) },
            0
        );
        tokio::time::timeout(WAIT, async {
            loop {
                if let Some(status) = gateway.child.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("graceful gateway shutdown");
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let pending: i64 = db
            .query_row(
                "SELECT count(*) FROM rust_chat_terminal_followups WHERE session_id=?1",
                [&session],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 1);
        drop(db);
        (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, &[]);
    }
    let base = &gateway.base;
    wait_for_message(
        &client,
        base,
        &owner,
        &session,
        "Background completion handled.",
    )
    .await;
    let history = session_messages(&client, base, &owner, &session).await;
    assert!(
        !history.contains("Premature wait answer.") && !history.contains("[WORK LEDGER]"),
        "{history}"
    );
    let requests = model.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|b| b["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["content"].as_str().is_some_and(
                    |s| s.starts_with("[system-notification: background command finished]")
                )))
            .count(),
        1
    );
    let request = requests.last().unwrap();
    assert_eq!(request["model"], "saved-chat-model");
    let prompt = request["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(prompt.contains(id), "{prompt}");
    if redeploy {
        assert!(prompt.contains("exit code unavailable"), "{prompt}");
        assert!(!prompt.contains("ledger-release"), "{prompt}");
    } else {
        assert!(prompt.contains("succeeded (exit code 0)"), "{prompt}");
        assert!(prompt.contains("ledger-exit-42"), "{prompt}");
    }
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let pending: i64 = db
        .query_row(
            "SELECT count(*) FROM rust_chat_terminal_followups WHERE session_id=?1",
            [&session],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pending, 0);
    assert_eq!(history.matches(r#""role":"user""#).count(), 1);
    assert!(requests.len() >= 5);
    for req in &requests[1..4] {
        let ledgers = req["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["content"].as_str())
            .filter(|s| s.starts_with("[WORK LEDGER]"))
            .collect::<Vec<_>>();
        assert_eq!(ledgers.len(), 1);
        assert!(ledgers[0].contains(id) && !ledgers[0].contains("ledger-release"));
    }
    assert!(
        requests[1]["messages"]
            .to_string()
            .contains("Read the existing note")
    );
    assert!(
        requests[3]["messages"]
            .to_string()
            .contains("READY none tracked")
    );
    model_task.abort();
}
