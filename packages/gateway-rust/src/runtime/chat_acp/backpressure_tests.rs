use super::*;
use crate::{
    providers::openai_stream::{BatchEventSink, ScopedBatchSink},
    security::consent_manager::ConsentManagerOptions,
};

pub(crate) fn burst_model(count: usize) -> AcpModel {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manager = ConsentManager::new(ConsentManagerOptions::default());
    let script = r#"
IFS= read -r init; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'
IFS= read -r new; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'
IFS= read -r prompt
i=0
while [ "$i" -lt "$1" ]; do
printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"%s"}}}}\n' "$i"
i=$((i + 1))
done
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
IFS= read -r done
"#;
    AcpModel {
        thread_execution: false,
        allow_session_approve_all: false,
        text_only: None,
        workflow: None,
        account: None,
        pool: None,
        project_sources: AcpProjectSources::Fixture(None),
        env: Vec::new(),
        config: AcpProviderConfig {
            id: "test".into(),
            command: "/bin/sh".into(),
            args: vec!["-c".into(), script.into(), "test".into(), count.to_string()],
            provider_type: "test".into(),
            execution_node_id: None,
        },
        cwd: dir,
        consent: manager.clone(),
        session_id: "gateway".into(),
        mcp: None,
        model: None,
        reasoning_effort: None,
        response_style: None,
        runtime_mode: Some(RuntimeMode::Supervised),
        persona: None,
        instructions: None,
        question_branch: false,
        steering: std::sync::Mutex::new(None),
    }
}

// Keep the real process handshake and identical numbered-frame assertions
// for both the short control run and the incident's measured pause.
#[tokio::test]
async fn reproduce_acp_cutoff() {
    run_cases(&[(66, 1000), (65, 4000), (66, 4000)]).await;
}

#[tokio::test]
#[ignore = "wall-clock replay of the 22.776 second incident"]
async fn reproduce_acp_cutoff_full_delay() {
    run_cases(&[(66, 22776)]).await;
}

async fn run_cases(cases_to_run: &[(usize, u64)]) {
    let mut cases = vec![];
    for &(count, pause) in cases_to_run {
        cases.push(tokio::spawn(async move {
            let model = burst_model(count);
            let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
            let saved = seen.clone();
            let batch: BatchEventSink = Arc::new(move |frames| {
                let saved = saved.clone();
                Box::pin(async move {
                    let first = {
                        let mut rows = saved.lock().unwrap();
                        let start: usize = rows.iter().sum();
                        for (i, frame) in frames.iter().enumerate() {
                            assert_eq!(frame["content"], (start + i).to_string());
                        }
                        rows.push(frames.len());
                        start == 0
                    };
                    if first {
                        tokio::time::sleep(Duration::from_millis(pause)).await;
                    }
                    Ok(())
                })
            });
            let one = batch.clone();
            let sink: EventSink = Arc::new(move |frame| one(vec![frame]));
            let scoped = ScopedBatchSink {
                sink_ptr: Arc::as_ptr(&sink) as *const () as usize,
                batch,
            };
            let cancel = ProcessCancellation::default();
            let result = tokio::time::timeout(
                Duration::from_secs(30),
                ACTIVE_BATCH_SINK.scope(
                    scoped,
                    model.stream(
                        json!({"messages":[{"role":"user","content":"hello"}]}),
                        &cancel,
                        sink,
                    ),
                ),
            )
            .await
            .unwrap();
            let error = match result {
                Ok(stream) => {
                    assert!(!stream.interrupted);
                    assert_eq!(
                        stream.content_text,
                        (0..count).map(|i| i.to_string()).collect::<String>()
                    );
                    None
                }
                Err(StreamFailure::Other(e)) => Some(e),
                Err(_) => panic!("unexpected failure"),
            };
            let rows = seen.lock().unwrap();
            eprintln!("sent={count} pause_ms={pause} batches={rows:?} error={error:?}");
            assert_eq!(
                rows.iter().sum::<usize>(),
                count,
                "lost updates after {pause} ms"
            );
            assert!(error.is_none());
        }));
    }
    let mut failed = 0;
    for case in cases {
        failed += usize::from(case.await.is_err());
    }
    assert_eq!(failed, 0);
}

#[tokio::test]
async fn acp_supervised_callback_and_cancel_work_during_blocked_write() {
    // The provider emits text once consent is pending. It can only create the
    // final marker if the decision gets back through the blocked text write.
    let mut model = burst_model(1);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("acp-control-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    model.config.args.push(dir.to_string_lossy().into_owned());
    let ask = r#"
printf '%s\n' '{"jsonrpc":"2.0","id":"read","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{"title":"Read"},"options":[{"optionId":"yes","kind":"allow_once"}]}}'
while [ ! -f "$2/pending" ]; do sleep 0.01; done
"#;
    let check = r#"
IFS= read -r reply
case "$reply" in *'"optionId":"yes"'*) printf yes > "$2/approved" ;; *) exit 1 ;; esac
IFS= read -r stop
"#;
    model.config.args[1] = model.config.args[1]
        .replace("i=0", &format!("{ask}\ni=0"))
        .replace("i=$((i + 1))", &format!("i=$((i + 1))\n{check}"));
    let pending = dir.join("pending");
    let committed = Arc::new(AtomicBool::new(false));
    let visible = committed.clone();
    model.consent = ConsentManager::new(ConsentManagerOptions {
        on_request: Some(Arc::new(move |_| {
            assert!(
                visible.load(Ordering::Acquire),
                "consent must follow the approval record"
            );
            std::fs::write(&pending, b"ready").map_err(|e| e.to_string())
        })),
        ..ConsentManagerOptions::default()
    });
    let consent = model.consent.clone();
    let entered = Arc::new(tokio::sync::Notify::new());
    let signal = entered.clone();
    let sink: EventSink = Arc::new(move |frame| {
        if frame["type"] == "tool.approval-required" {
            let committed = committed.clone();
            return Box::pin(async move {
                tokio::task::yield_now().await;
                committed.store(true, Ordering::Release);
                Ok(())
            });
        }
        assert_eq!(frame["type"], "token");
        signal.notify_one();
        Box::pin(std::future::pending())
    });
    let scoped = ScopedBatchSink {
        sink_ptr: Arc::as_ptr(&sink) as *const () as usize,
        batch: Arc::new(|_| panic!("unexpected batch")),
    };
    let cancel = ProcessCancellation::default();
    let stop = cancel.clone();
    let run = tokio::spawn(async move {
        ACTIVE_BATCH_SINK
            .scope(
                scoped,
                model.stream(
                    json!({"messages":[{"role":"user","content":"read status"}]}),
                    &cancel,
                    sink,
                ),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        entered.notified().await;
        let requests = consent.list_pending(Some("gateway"));
        assert_eq!(requests.len(), 1);
        assert!(
            consent
                .approve(&requests[0].snapshot().id, None, None)
                .unwrap()
        );
        while !dir.join("approved").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        stop.cancel();
        let reply = run.await.unwrap().unwrap();
        assert!(reply.interrupted);
        assert!(reply.content_text.is_empty());
        assert_eq!(consent.pending_count(), 0);
    })
    .await
    .expect("approval and cancellation waited for the blocked write");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn acp_failed_writer_returns_once_without_replaying_provider_work() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = calls.clone();
    let batch: BatchEventSink = Arc::new(move |_| {
        let index = observed.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if index == 0 {
                Ok(())
            } else {
                Err("storage refused the next batch".into())
            }
        })
    });
    let one = batch.clone();
    let sink: EventSink = Arc::new(move |frame| one(vec![frame]));
    let scoped = ScopedBatchSink {
        sink_ptr: Arc::as_ptr(&sink) as *const () as usize,
        batch,
    };
    let model = burst_model(66);
    let result = ACTIVE_BATCH_SINK
        .scope(
            scoped,
            model.stream(
                json!({"messages":[{"role":"user","content":"read status"}]}),
                &ProcessCancellation::default(),
                sink,
            ),
        )
        .await;
    assert!(
        matches!(result, Err(StreamFailure::Other(ref error)) if error == "storage refused the next batch")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
