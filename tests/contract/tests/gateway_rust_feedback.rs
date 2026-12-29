#[path = "../src/internal_driver.rs"]
mod internal_driver;
use jait_gateway::services::{
    notifications::{Broadcast, NotificationService, NotificationSink, Subscription},
    usage_refresh_cache::{
        FailurePredicate, RefreshError, RefreshFuture, RefreshOptions, UsageRefreshCache,
    },
    usage_summary::summarize_provider_usage,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::sync::oneshot;
const NOW: &str = "2026-10-18T12:00:00.000Z";
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn vectors() -> Value {
    serde_json::from_str(include_str!("../vectors/native-feedback.json")).unwrap()
}
fn reference(call: Value) -> Value {
    let dir = root()
        .join(".jait/artifacts/gateway-rust/native-feedback")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    internal_driver::call(&root(), &dir, json!({"version":1,"calls":[call]}), &|| {
        false
    })
    .unwrap()[0]
        .clone()
}
fn notifications(vector: &Value) -> Value {
    let mut call = vector.clone();
    call["op"] = json!("nativefeedback.notifications");
    call["now"] = json!(NOW);
    let expected = reference(call);
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let broadcast_error = Arc::new(AtomicBool::new(false));
    let log = events.clone();
    let error = broadcast_error.clone();
    let broadcast: Broadcast = Arc::new(move |event| {
        log.lock()
            .unwrap()
            .push(json!({"kind":"broadcast","event":event}));
        if error.load(Ordering::SeqCst) {
            Err("broadcast failed".into())
        } else {
            Ok(())
        }
    });
    let service = NotificationService::with_clock(broadcast, Arc::new(|| 1_792_324_800_000));
    let slot = Arc::new(Mutex::new(Some(service.clone())));
    let callbacks = Arc::new(Mutex::new(HashMap::<String, NotificationSink>::new()));
    let subscriptions = Arc::new(Mutex::new(HashMap::<String, Subscription>::new()));
    for (name, behavior) in vector["sinks"].as_object().unwrap() {
        let key = name.clone();
        let name = name.clone();
        let behavior = behavior.clone();
        let log = events.clone();
        let slot = slot.clone();
        let callbacks_ref = callbacks.clone();
        let subscriptions = subscriptions.clone();
        let fired = AtomicBool::new(false);
        let sink: NotificationSink = Arc::new(move |payload| {
            log.lock()
                .unwrap()
                .push(json!({"kind":"sink","name":name,"payload":payload}));
            if behavior["op"] == "throw" {
                return Err("sink failed".into());
            }
            if behavior["op"] == "mutate" {
                payload[behavior["key"].as_str().unwrap()] = behavior["value"].clone();
            }
            if !fired.swap(true, Ordering::SeqCst) {
                if behavior["op"] == "remove"
                    && let Some(sub) = subscriptions
                        .lock()
                        .unwrap()
                        .get(behavior["alias"].as_str().unwrap())
                {
                    sub.unsubscribe();
                }
                if behavior["op"] == "append" {
                    let callback = callbacks_ref
                        .lock()
                        .unwrap()
                        .get(behavior["name"].as_str().unwrap())
                        .unwrap()
                        .clone();
                    let service = slot.lock().unwrap().clone().unwrap();
                    service.add_sink(callback);
                }
            }
            Ok(())
        });
        callbacks.lock().unwrap().insert(key, sink);
    }
    let mut results = vec![];
    for step in vector["steps"].as_array().unwrap() {
        let result: Result<(), String> = (|| {
            match step["op"].as_str().unwrap() {
                "add" => {
                    let callback = callbacks
                        .lock()
                        .unwrap()
                        .get(step["name"].as_str().unwrap())
                        .unwrap()
                        .clone();
                    subscriptions.lock().unwrap().insert(
                        step["alias"].as_str().unwrap().into(),
                        service.add_sink(callback),
                    );
                }
                "remove" => {
                    if let Some(sub) = subscriptions
                        .lock()
                        .unwrap()
                        .get(step["alias"].as_str().unwrap())
                    {
                        sub.unsubscribe();
                    }
                }
                "send" => {
                    broadcast_error.store(step["broadcastError"] == true, Ordering::SeqCst);
                    service.send(step["notification"].as_object().unwrap())?;
                }
                "notify" => {
                    broadcast_error.store(step["broadcastError"] == true, Ordering::SeqCst);
                    service.notify(
                        step["level"].as_str().unwrap(),
                        step["title"].as_str().unwrap(),
                        step["body"].as_str().unwrap(),
                        step["link"].as_str(),
                    )?;
                }
                _ => panic!("unknown step"),
            }
            Ok(())
        })();
        results.push(match result {
            Ok(()) => Value::Null,
            Err(error) => json!({"error":error}),
        });
    }
    let actual = json!({"results":results,"events":*events.lock().unwrap()});
    subscriptions.lock().unwrap().clear();
    callbacks.lock().unwrap().clear();
    *slot.lock().unwrap() = None;
    assert_eq!(actual, expected, "{}", vector["name"]);
    actual
}
#[test]
fn notification_broadcast_and_best_effort_sinks_match_reference() {
    let v = notifications(&vectors()["notifications"][0]);
    assert_eq!(v["results"][7], json!({"error":"broadcast failed"}));
    let events = v["events"].as_array().unwrap();
    assert_eq!(events[0]["kind"], "broadcast");
    assert_eq!(events[1]["name"], "a");
    assert_eq!(events[3]["payload"]["fromB"], true);
}
#[test]
fn notification_live_array_and_unsubscribe_identity_match_reference() {
    let values = vectors();
    let v = notifications(&values["notifications"][1]);
    let names = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec!["a", "b", "b", "c", "a", "c", "d", "a", "c", "d"]
    );
    let v = notifications(&values["notifications"][2]);
    assert_eq!(v["events"][2]["name"], "b");
}
#[test]
fn usage_summary_preserves_quota_order_labels_plan_precedence_and_error_metadata() {
    for v in vectors()["summary"].as_array().unwrap() {
        let mut call = v.clone();
        call["op"] = json!("nativefeedback.summary");
        call["now"] = json!(NOW);
        let expected = reference(call);
        let actual = summarize_provider_usage(
            v["accounts"].as_array().unwrap(),
            v["quotas"].as_array().unwrap(),
            &v["options"],
            NOW,
        );
        assert_eq!(actual, expected, "{}", v["name"]);
    }
}
#[tokio::test]
async fn open_router_key_usage_and_errors_match_typescript_without_network_access() {
    use jait_gateway::services::{
        backend_usage::BackendUsageRefresher,
        subscription_usage_fetchers::{UsageResponse, UsageTransport},
    };
    let cases = json!([
        {"missing":true},
        {"body":{"data":{"usage":1.25,"limit_remaining":null,"other":"ignore"}}},
        {"body":{"data":{"usage":0.75,"limit_remaining":0.0}}},
        {"body":{"data":{"usage":9.5,"limit_remaining":1.25,"expires_at":"2999-01-01"}}},
        {"body":{"data":{"usage":2,"limit_remaining":0,"expires_at":"2000-01-01"}}},
        {"body":{"data":{"usage":2,"limit_remaining":1,"is_management_key":true}}},
        {"body":{"data":{"usage":2,"limit_remaining":1,"is_provisioning_key":true}}},
        {"body":{"data":{"usage":"bad","limit_remaining":0}}},
        {"body":{"data":{"usage":2,"limit_remaining":"bad"}}},
        {"body":{"data":{"usage":2}}},
        {"body":{}},
        {"status":429,"body":{"error":"private"}},
        {"status":401,"body":{"error":"private"}}
    ]);
    let expected = reference(json!({"op":"nativefeedback.openRouter","now":NOW,"cases":cases}));
    let refresh = BackendUsageRefresher::new(None);
    let trace = Arc::new(Mutex::new(Vec::new()));
    assert_eq!(
        expected["results"].as_array().unwrap().len(),
        cases.as_array().unwrap().len()
    );
    for (index, item) in cases.as_array().unwrap().iter().enumerate() {
        let status = item["status"].as_u64().unwrap_or(200) as u16;
        let body = item["body"].to_string();
        let log = trace.clone();
        let transport: UsageTransport = Arc::new(move |request| {
            assert_eq!(request.timeout_ms, 2000);
            assert_eq!(request.method, "GET");
            let authorized =
                request.headers == [("Authorization".to_owned(), "Bearer fixture".to_owned())];
            log.lock().unwrap().push(json!([
                request.url,
                request.redirect.as_str(),
                authorized,
                request.timeout_ms > 0
            ]));
            let bytes = body.as_bytes().to_vec();
            Box::pin(async move { Ok(UsageResponse::with_chunks(status, vec![bytes])) })
        });
        let key = (item["missing"] != true).then_some("fixture");
        let value = refresh
            .open_router(&format!("fixture-{index}"), key, false, &transport)
            .await;
        let outcome = &expected["results"][index];
        if let Some(data) = value.open_router_key_usage {
            let actual = json!(data);
            assert_eq!(outcome.as_object().unwrap().len(), 2);
            assert_eq!(
                actual["usage"].as_f64().unwrap(),
                outcome["usage"].as_f64().unwrap()
            );
            if outcome["limitRemaining"].is_null() {
                assert_eq!(actual.get("limitRemaining"), Some(&Value::Null));
            } else {
                assert_eq!(
                    actual["limitRemaining"].as_f64().unwrap(),
                    outcome["limitRemaining"].as_f64().unwrap()
                );
            }
        } else {
            assert_eq!(value.error.as_deref().unwrap(), outcome.as_str().unwrap());
        }
    }
    assert_eq!(json!(*trace.lock().unwrap()), expected["trace"]);
}

#[test]
fn usage_retry_after_deadlines_and_errors_match_typescript() {
    let headers = [
        Some("3600"),
        Some("0002"),
        Some("Thu, 01 Jan 1970 01:00:00 GMT"),
        Some("2026-10-18T13:00:00.000Z"),
        Some("invalid"),
        Some(""),
        None,
    ];
    let now = 176_000;
    let expected = reference(json!({
        "op": "nativefeedback.retryAfter", "provider": "Claude", "headers": headers, "now": now,
    }));
    let actual: Vec<_> = headers
        .into_iter()
        .map(|header| {
            let error = RefreshError::from_retry_after("Claude", header, now);
            json!({"message": error.as_str(), "retryAt": error.retry_at_ms()})
        })
        .collect();
    assert_eq!(json!(actual), expected);
}

type Handles = Vec<(String, RefreshFuture<Value>)>;
type Releases = Arc<Mutex<BTreeMap<String, oneshot::Sender<()>>>>;
fn run(
    cache: &UsageRefreshCache<Value>,
    step: &Value,
    handles: &mut Handles,
    loads: &Arc<Mutex<Vec<String>>>,
    releases: &Releases,
) -> Value {
    let name = step["handle"].as_str().unwrap().to_string();
    let held = step["hold"] == true;
    let value = step["value"].clone();
    let error = if let Some(deadline) = step["errorRetryAt"].as_i64() {
        let header = chrono::DateTime::from_timestamp_millis(deadline)
            .unwrap()
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        Some(RefreshError::from_retry_after("Claude", Some(&header), 0))
    } else {
        step["error"].as_str().map(RefreshError::from)
    };
    let value_retry_at = step["valueRetryAt"].as_i64();
    let log = loads.clone();
    let releases = releases.clone();
    let loader_name = name.clone();
    let options = RefreshOptions {
        force: step["force"] == true,
        failed: (step["failed"] == true)
            .then(|| Arc::new(|_: &Value| true) as FailurePredicate<Value>),
        retry_at: Some(Arc::new(move |_| value_retry_at)),
    };
    let future = cache.run(
        step["key"].as_str().unwrap(),
        move || async move {
            log.lock().unwrap().push(loader_name.clone());
            if held {
                let (send, receive) = oneshot::channel();
                releases.lock().unwrap().insert(loader_name, send);
                receive.await.map_err(|_| "fixture release lost")?;
            }
            if let Some(error) = error {
                Err(error)
            } else {
                Ok(value)
            }
        },
        options,
    );
    let same = handles
        .iter()
        .find(|(_, previous)| RefreshFuture::ptr_eq(previous, &future))
        .map(|(alias, _)| alias.clone());
    handles.push((name, future));
    json!({"sameAs":same})
}
async fn cache(vector: &Value) -> Value {
    let mut call = vector.clone();
    call["op"] = json!("nativefeedback.cache");
    let expected = tokio::task::spawn_blocking(move || reference(call))
        .await
        .unwrap();
    let clock = Arc::new(AtomicI64::new(vector["now"].as_i64().unwrap()));
    let source = clock.clone();
    let service = UsageRefreshCache::new(Arc::new(move || source.load(Ordering::SeqCst)));
    let loads = Arc::new(Mutex::new(Vec::new()));
    let releases = Arc::new(Mutex::new(BTreeMap::new()));
    let mut handles = vec![];
    let mut results = vec![];
    for step in vector["steps"].as_array().unwrap() {
        let result = match step["op"].as_str().unwrap() {
            "run" => run(&service, step, &mut handles, &loads, &releases),
            "time" => {
                clock.store(step["now"].as_i64().unwrap(), Ordering::SeqCst);
                Value::Null
            }
            "release" => {
                releases
                    .lock()
                    .unwrap()
                    .remove(step["handle"].as_str().unwrap())
                    .unwrap()
                    .send(())
                    .unwrap();
                Value::Null
            }
            "await" => {
                let handle = handles
                    .iter()
                    .find(|(name, _)| name == step["handle"].as_str().unwrap())
                    .unwrap()
                    .1
                    .clone();
                match handle.await {
                    Ok(value) => json!({"ok":value}),
                    Err(error) => json!({"error":error.as_str()}),
                }
            }
            "bulk" => {
                let start = handles.len();
                for i in 0..step["count"].as_u64().unwrap() {
                    run(
                        &service,
                        &json!({"key":format!("bulk{i}"),"handle":format!("bulk{i}"),"value":i}),
                        &mut handles,
                        &loads,
                        &releases,
                    );
                }
                for (_, future) in &handles[start..] {
                    future.clone().await.unwrap();
                }
                Value::Null
            }
            _ => panic!("unknown step"),
        };
        results.push(result);
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }
    let actual = json!({"results":results,"loads":*loads.lock().unwrap()});
    assert_eq!(actual, expected, "{}", vector["name"]);
    actual
}
#[tokio::test]
async fn usage_cache_shares_active_requests_and_refreshes_immediately_after_completion() {
    let v = cache(&vectors()["cache"][0]).await;
    assert_eq!(v["results"][2]["sameAs"], "first");
    assert_eq!(
        v["loads"],
        json!(["first", "immediate", "forced", "expired"])
    );
}
#[tokio::test]
async fn usage_cache_reuses_failures_and_caps_backoff_then_resets_after_success() {
    cache(&vectors()["cache"][1]).await;
    cache(&vectors()["cache"][2]).await;
}
#[tokio::test]
async fn usage_cache_capacity_and_expired_eviction_match_reference() {
    cache(&vectors()["cache"][3]).await;
}
#[tokio::test]
async fn usage_cache_keeps_active_work_when_waiters_drop_and_never_evicts_it() {
    let clock = Arc::new(AtomicI64::new(0));
    let source = clock.clone();
    let cache = UsageRefreshCache::new(Arc::new(move || source.load(Ordering::SeqCst)));
    let (send, receive) = oneshot::channel();
    let first = cache.run(
        "active",
        move || async move { receive.await.map_err(|e| e.to_string().into()) },
        RefreshOptions::default(),
    );
    drop(first);
    for i in 0..999 {
        cache
            .run(
                &format!("bulk{i}"),
                || async { Ok(()) },
                RefreshOptions::default(),
            )
            .await
            .unwrap();
    }
    assert!(
        cache
            .run("blocked", || async { Ok(()) }, RefreshOptions::default())
            .await
            .is_err()
    );
    clock.store(300_000, Ordering::SeqCst);
    cache
        .run("new", || async { Ok(()) }, RefreshOptions::default())
        .await
        .unwrap();
    let shared = cache.run(
        "active",
        || async { Err("must not load".into()) },
        RefreshOptions {
            force: true,
            ..RefreshOptions::default()
        },
    );
    send.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(1), shared)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn usage_cache_manual_refresh_bypasses_settled_failure_backoff() {
    let v = cache(&vectors()["cache"][4]).await;
    assert_eq!(v["loads"], json!(["a", "b", "c", "d", "e"]));
}

#[tokio::test]
async fn usage_cache_honors_retry_deadlines_from_errors_and_failed_values() {
    let v = cache(&vectors()["cache"][5]).await;
    assert_eq!(
        v["loads"],
        json!([
            "limited",
            "retry",
            "recover",
            "limited_again",
            "forced_recovery"
        ])
    );
}

#[test]
fn provider_retry_after_ignores_invalid_numbers_and_matches_reference_delays() {
    use jait_gateway::providers::provider_retry::parse_retry_after_ms;

    let headers = [
        None,
        Some(""),
        Some("NaN"),
        Some("Infinity"),
        Some("-Infinity"),
        Some("broken"),
        Some("12"),
        Some("-1"),
        Some("0.125"),
        Some("0x10"),
        Some("\u{feff}2\u{feff}"),
        Some("Wed, 21 Oct 2015 07:28:00 GMT"),
    ];
    let parsed = headers.map(parse_retry_after_ms);
    let now = chrono::DateTime::parse_from_rfc3339(NOW)
        .unwrap()
        .timestamp_millis();
    let tool_loop =
        headers.map(|header| jait_gateway::tools::agent_loop::parse_retry_after_ms(header, now));
    assert_eq!(json!(tool_loop), json!(parsed));
    assert_eq!(parsed[2], None);
    assert_eq!(parsed[5], None);
    assert_eq!(parsed[8], Some(125));
    assert_eq!(
        json!(parsed),
        reference(json!({
            "op":"nativefeedback.providerRetryAfter", "headers":headers, "now":NOW,
        }))
    );
}

#[test]
fn provider_retry_classification_backoff_and_notices_match_reference() {
    use jait_gateway::providers::provider_retry::{
        MAX_PROVIDER_RETRY_ATTEMPTS, classify, parse_retry_after_text_ms, provider_retry_delay_ms,
    };
    let cases = [
        (None, "Rate limited — wait\u{00a0}500 ms".to_owned()),
        (Some(429), "try again in 5 msec".to_owned()),
        (Some(503), "try again in 1.5 seconds, 750ms".to_owned()),
        (Some(429), "retry in 1m30s".to_owned()),
        (Some(429), "retry in 1m31s".to_owned()),
        (Some(429), "please log in".to_owned()),
        (
            None,
            "Session is busy with other work, such as a compaction".into(),
        ),
        (None, "Session is busy with other work".into()),
        (None, "COMPACT is still active, retry in 10s".into()),
        (None, "still running: compaction".into()),
        (None, "compact\rongoing".into()),
        (None, "compact\u{2028}ongoing".into()),
        (None, format!("compact{}ongoing", "😀".repeat(60))),
        (None, format!("compact{}ongoing", "😀".repeat(61))),
        (Some(429), "compaction ongoing".into()),
        (None, "compaction ongoing, billing".into()),
        (None, "compaction ongoing, retry in 2m".into()),
        (None, "word_429_rest".to_owned()),
        (None, "é429é".to_owned()),
        (None, "preoverloaded".to_owned()),
        (None, "429 exceeded your\nquota".to_owned()),
        (None, "429 exceeded your trial quota".to_owned()),
        (None, "429 exceeded yourquota".to_owned()),
        (None, "429\u{00a0}\u{feff} cost".to_owned()),
        (Some(502), format!("a{}x", "😀".repeat(93))),
        (Some(502), format!("a{}", "😀".repeat(100))),
    ];
    let expected = reference(json!({"op":"nativefeedback.providerRetryPolicy", "now":NOW,
        "cases":cases.iter().map(|(status,message)| {
            let mut input=json!({"message":message});
            if let Some(status)=status { input["status"]=json!(status); }
            input
        }).collect::<Vec<_>>()
    }));
    let actual = cases.iter().map(|(status, message)| {
        let classified = classify(*status, Some(message));
        let delay = classified.as_ref().map(|c| provider_retry_delay_ms(2, c.retry_after_ms));
        let notice = classified.as_ref().zip(delay).map(|(c, delay)| c.message(2, MAX_PROVIDER_RETRY_ATTEMPTS, delay));
        let classification = classified.map(|c| json!({"reason":c.reason.as_str(),"retryAfterMs":c.retry_after_ms,"detail":c.detail}));
        json!({"wait":parse_retry_after_text_ms(Some(message)),"classification":classification,"delay":delay,"notice":notice})
    }).collect::<Vec<_>>();
    assert_eq!(json!(actual), expected);
}

#[tokio::test]
async fn acp_retry_can_follow_session_metadata_and_fences_output_consent_and_cancellation() {
    use jait_gateway::{
        execution::process_runner::ProcessCancellation,
        providers::acp_provider::{
            AcpOwnerEvent, AcpProviderConfig, AcpSessionOwner, AcpTransport,
        },
    };

    let fixture = root().join("tests/contract/fixtures/acp-retry.mjs");
    // The transport clears its environment. CI installs Node outside the system search path.
    let env = BTreeMap::from([(
        "PATH".into(),
        std::env::var("PATH").expect("Node search path"),
    )]);
    for (scenario, expected_prompts) in [
        ("metadata", 2),
        ("content", 1),
        ("approval", 1),
        ("cancel", 1),
    ] {
        let work = root()
            .join(".jait/artifacts/gateway-rust/native-feedback")
            .join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&work).unwrap();
        let prompts = work.join("native-prompts");
        let config = AcpProviderConfig {
            id: "retry-fixture".into(),
            command: "node".into(),
            provider_type: "retry-fixture".into(),
            args: vec![
                fixture.to_str().unwrap().into(),
                scenario.into(),
                prompts.to_str().unwrap().into(),
            ],
            execution_node_id: None,
        };
        let cancellation = ProcessCancellation::default();
        let (transport, updates, _) =
            AcpTransport::spawn(&config, work.to_str().unwrap(), &env).unwrap();
        let (owner, mut events) = AcpSessionOwner::start_cancellable(
            transport,
            updates,
            "session".into(),
            "agent".into(),
            "turn".into(),
            json!([{"type":"text","text":"Check retry sequencing"}]),
            cancellation.clone(),
        )
        .unwrap();
        let mut trace = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(event) = events.recv().await {
                match event.event {
                    AcpOwnerEvent::Update(event) => {
                        let event = event.to_value();
                        match event["type"].as_str() {
                            Some("provider_retry") => {
                                trace.push(json!([
                                    "retry",
                                    event["reason"],
                                    event["attempt"],
                                    event["delayMs"]
                                ]));
                                if scenario == "cancel" {
                                    cancellation.cancel();
                                }
                            }
                            Some("token") => trace.push(json!(["token", event["content"]])),
                            Some("activity") if event["kind"] == "available_commands_update" => {
                                trace.push(json!(["commands"]))
                            }
                            _ => {}
                        }
                    }
                    AcpOwnerEvent::Steering(_) => trace.push(json!(["steering"])),
                    AcpOwnerEvent::Approval(_) => trace.push(json!(["approval"])),
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("ACP case {scenario} did not settle"));
        let settled = owner.settle().await.unwrap();
        assert_eq!(
            settled.result.is_ok(),
            scenario == "metadata",
            "{} {:?}",
            scenario,
            settled.result
        );
        assert_eq!(
            fs::read_to_string(&prompts).unwrap().lines().count(),
            expected_prompts,
            "{scenario}"
        );
        let actual =
            json!({"trace":trace,"prompts":expected_prompts,"completed":settled.result.is_ok()});
        match scenario {
            "metadata" | "content" => {
                let expected = tokio::task::spawn_blocking(move || reference(json!({"op":"nativefeedback.acpRetryTrace","scenario":scenario,"workDir":work}))).await.unwrap();
                assert_eq!(actual, expected);
            }
            "approval" => assert_eq!(actual["trace"], json!([["approval"]])),
            "cancel" => assert_eq!(actual["trace"], json!([["retry", "rate_limit", 1, 10000]])),
            _ => unreachable!(),
        }
    }
}

#[test]
fn opencode_free_quota_is_terminal_and_hides_provider_details() {
    use jait_gateway::providers::{openai_stream::format_llm_error, provider_retry::classify};
    let body = r#"{"error":{"type":"FreeUsageLimitError","message":"private account detail"}}"#;
    assert!(classify(Some(429), Some(body)).is_none());
    assert_eq!(
        format_llm_error(429, body),
        "The provider's free usage limit has been reached."
    );
    // Ordinary throttling must still allow backoff.
    assert!(classify(Some(429), Some("retry in 5s")).is_some());
}
