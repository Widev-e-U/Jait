#[path = "../src/internal_driver.rs"]
mod internal_driver;
use jait_gateway::{
    db,
    services::{
        chat_loops::{self, ChatLoop, ChatLoopService, LoopRuntime},
        sessions::SessionService,
    },
    tools::loop_tools::{self, LoopContext},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, AtomicUsize, Ordering},
    },
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn units(s: &str) -> Value {
    json!(s.encode_utf16().collect::<Vec<_>>())
}
fn view(v: Value) -> Value {
    match v {
        Value::String(s) => units(&s),
        Value::Array(v) => Value::Array(v.into_iter().map(view).collect()),
        Value::Object(v) => Value::Object(v.into_iter().map(|(k, v)| (k, view(v))).collect()),
        v => v,
    }
}
fn loop_view(s: &ChatLoop) -> Value {
    let mut value = json!({"id":s.id.0,"goal":s.goal.0,"criteria":s.criteria.iter().map(|s|s.0.clone()).collect::<Vec<_>>(),"status":units(&s.status),"iteration":s.iteration,"revision":s.revision,"checkedIteration":s.checked_iteration,"summary":s.summary.0,"nextMessage":s.next_message.0,"evidence":s.evidence.iter().map(|s|s.0.clone()).collect::<Vec<_>>(),"updatedAt":s.updated_at.0});
    if !s.progress_updates.is_empty() {
        value["progressUpdates"] = view(json!(s.progress_updates));
    }
    if let Some(milestones) = &s.milestones {
        value["milestones"] = json!(milestones.iter().map(|s| s.0.clone()).collect::<Vec<_>>());
    }
    if let Some(completed) = s.completed_milestones {
        value["completedMilestones"] = json!(completed);
    }
    if let Some(max_turns) = s.max_turns {
        value["maxTurns"] = json!(max_turns);
    }
    if let Some(measurement) = &s.measurement {
        value["measurement"] = view(json!(measurement));
    }
    if let Some(steering) = &s.steering {
        value["steering"] = units(steering);
    }
    if let Some(continuation) = &s.continuation {
        let mut entry = json!({"iteration":continuation.iteration,"decision":units(&continuation.decision),"reviewedAt":continuation.reviewed_at.0});
        if let Some(wait_until) = continuation.wait_until {
            entry["waitUntil"] = json!(wait_until);
        }
        value["continuation"] = entry;
    }
    if let Some(duration) = s.last_turn_duration_ms {
        value["lastTurnDurationMs"] = json!(duration);
    }
    if let Some(summary) = &s.last_turn_summary {
        value["lastTurnSummary"] = json!(summary.0);
    }
    if let Some(wait) = &s.wait_for_execution {
        value["waitForExecution"] =
            json!({"terminalId":wait.terminal_id.0,"executionId":wait.execution_id.0});
    }

    if let Some(criteria) = &s.execution_criteria {
        value["executionCriteria"] = json!(criteria);
    }
    if let Some(evidence) = &s.execution_evidence {
        value["executionEvidence"] = view(json!(evidence));
    }
    for (key, number) in [
        ("budgetStartIteration", s.budget_start_iteration),
        ("maxTurns", s.max_turns),
        ("lastTurnDurationMs", s.last_turn_duration_ms),
        ("stalledChecks", s.stalled_checks),
        ("uncheckedTurns", s.unchecked_turns),
    ] {
        if let Some(number) = number {
            value[key] = json!(number);
        }
    }
    if let Some(m) = &s.monitor {
        let mut monitor = json!({"status":units(&m.status),"reviewedRevision":m.reviewed_revision,"reviewedAt":m.reviewed_at.0,"criteriaPassed":m.criteria_passed,"progress":units(&m.progress),"reason":m.reason.0});
        if let Some(model) = &m.model {
            monitor["model"] = json!(model.0);
        }
        if let Some(duration) = m.duration_ms {
            monitor["durationMs"] = json!(duration);
        }
        value["monitor"] = monitor;
    }
    value
}
fn optional(s: Option<ChatLoop>) -> Value {
    s.as_ref().map(loop_view).unwrap_or(Value::Null)
}
fn numeric(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(values) => Value::Array(values.into_iter().map(numeric).collect()),
        Value::Object(values) => {
            Value::Object(values.into_iter().map(|(k, v)| (k, numeric(v))).collect())
        }
        v => v,
    }
}
fn reference(call: Value) -> Value {
    internal_driver::call(
        &root(),
        &root()
            .join(".jait/artifacts/gateway-rust/chat-loops/contracts")
            .join(uuid::Uuid::new_v4().to_string()),
        json!({"version":1,"calls":[call]}),
        &|| false,
    )
    .unwrap()[0]
        .clone()
}
fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}
fn compare(call: Value) {
    compare_native(call);
}
fn compare_native(mut call: Value) -> Value {
    call["op"] = json!("nativechatloops.sequence");
    let expected = reference(call.clone());
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db::migrate_database(&db).unwrap();
    let defaults = vec![json!({"id":"chat","userId":"owner","status":"active","metadata":null})];
    for s in call["sessions"].as_array().unwrap_or(&defaults) {
        db.execute("INSERT INTO sessions(id,user_id,name,status,metadata,created_at,last_active_at,viewed_at) VALUES(?,?,?,?,?,?,?,?)",
            rusqlite::params![s["id"].as_str().unwrap(),s["userId"].as_str(),s["name"].as_str().unwrap_or("Fixture"),s["status"].as_str().unwrap_or("active"),s["metadata"].as_str(),"2026-10-23T00:00:00.000Z","2026-10-23T00:00:00.000Z","2026-10-23T00:00:00.000Z"]).unwrap();
    }
    let now = Arc::new(AtomicI64::new(
        call["now"].as_i64().unwrap_or(1792713600000),
    ));
    let count = Arc::new(AtomicUsize::new(0));
    let events = Arc::new(Mutex::new(vec![]));
    let runtime = LoopRuntime {
        clock: {
            let now = now.clone();
            Arc::new(move || now.load(Ordering::SeqCst))
        },
        ids: {
            let count = count.clone();
            let ids = call["ids"].as_array().cloned().unwrap_or_default();
            Arc::new(move || {
                let i = count.fetch_add(1, Ordering::SeqCst);
                ids.get(i)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or(format!("loop-{i}"))
            })
        },
        wake: Some({
            let events = events.clone();
            let error = string(&call, "wakeError").map(str::to_owned);
            Arc::new(move |id| {
                events
                    .lock()
                    .unwrap()
                    .push(view(json!({"op":"wake","id":id})));
                error.clone().map_or(Ok(()), Err)
            })
        }),
        broadcast: Some({
            let events = events.clone();
            let error = string(&call, "broadcastError").map(str::to_owned);
            Arc::new(move |user, event| {
                events
                    .lock()
                    .unwrap()
                    .push(view(json!({"op":"broadcast","user":user,"event":event})));
                error.clone().map_or(Ok(()), Err)
            })
        }),
        // The reference driver never raises a session wait, so waiting
        // checks always fail its pending-question guard in this harness.
        pending_blocking_question: Some(Arc::new(|_| false)),
    };
    let mut service = ChatLoopService::new(&db, runtime.clone());
    let mut results = vec![];
    let mut reviews = vec![];
    let mut review_index = 0;
    let executor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for step in call["steps"].as_array().unwrap() {
        let id = string(step, "id").unwrap_or("chat");
        let user = string(step, "user");
        let result = (|| -> Result<Value, String> {
            Ok(match step["op"].as_str().unwrap(){
                "get"=>optional(service.get(id,user)?),
                "goal"=>loop_view(&service.goal(id,step["input"].get("goal"),step["input"].get("criteria"),user)?),
                "control"=>loop_view(&service.control(id,step["action"].as_str().unwrap(),user)?),
                "answer"=>optional(service.resume_after_answer(id,step["requestId"].as_str().unwrap(),user)?),
                "check"=>loop_view(&service.check(id,&step["input"],user)?),
                "monitored"=>loop_view(&run_monitored(&service, id, user, &step["input"], step, &call, &executor, &mut reviews, &mut review_index)?),
                "finish"=>optional(service.finish_turn(id,string(step,"error"),step["cancelled"]==true,None,None,false)?),
                "running"=>json!(service.running()?.into_iter().map(|s|json!({"sessionId":units(&s.session_id),"loop":loop_view(&s.r#loop)})).collect::<Vec<_>>()),
                "instructions"=>chat_loops::chat_loop_instructions(service.get(id,user)?.as_ref()).map(|v|json!(v.0)).unwrap_or(Value::Null),
                "tool"=>{
                    let c=&step["context"];let context=LoopContext{session_id:string(c,"sessionId").unwrap_or(id).into(),user_id:string(c,"userId").map(str::to_owned),thread_id:string(c,"threadId").map(str::to_owned),api_keys:c.get("apiKeys").map(|k| serde_json::from_value(k.clone()).unwrap()),..LoopContext::default()};
                    let input=step.get("input").cloned().unwrap_or(json!({}));
                    let result=if step["name"] == "loop.check" && c.get("apiKeys").is_some() && context.user_id.is_some() && context.thread_id.as_deref().is_none_or(|t| t.is_empty() || t == context.session_id) {
                        let mut configured = call.clone(); configured["monitor"]["keys"] = c["apiKeys"].clone();
                        match run_monitored(&service, &context.session_id, context.user_id.as_deref(), &input, step, &configured, &executor, &mut reviews, &mut review_index) {
                            Ok(state) => loop_tools::LoopToolResult{ok:true,message:loop_tools::describe_loop("loop.check",Some(&state)),data:Some(Some(state))},
                            Err(message) => loop_tools::LoopToolResult{ok:false,message,data:None},
                        }
                    } else { loop_tools::execute(step["name"].as_str().unwrap(),&input,&context,&service) };
                    let mut value=json!({"ok":result.ok,"message":units(&result.message)});
                    if let Some(data)=result.data{value["data"]=optional(data);}
                    value
                }
                "restart"=>{service=ChatLoopService::new(&db,runtime.clone());Value::Null}
                "sql"=>{db.execute_batch(step["sql"].as_str().unwrap()).map_err(|e|e.to_string())?;Value::Null}
                "advance"=>{now.fetch_add(step["ms"].as_i64().unwrap(),Ordering::SeqCst);Value::Null}
                _=>panic!("unknown step"),
            })
        })();
        results.push(match result {
            Ok(value) => json!({"value":value}),
            Err(error) => json!({"error":error}),
        });
    }
    let mut query = db
        .prepare("SELECT id,user_id,status,metadata FROM sessions ORDER BY id")
        .unwrap();
    let sessions:Vec<Value>=query.query_map([],|row|Ok(json!({"id":row.get::<_,String>(0)?,"user_id":row.get::<_,Option<String>>(1)?,"status":row.get::<_,Option<String>>(2)?,"metadata":row.get::<_,Option<String>>(3)?}))).unwrap().map(Result::unwrap).collect();
    let mut actual =
        json!({"results":results,"events":*events.lock().unwrap(),"sessions":sessions});
    if call.get("monitor").is_some() {
        actual["reviews"] = json!(reviews);
    }
    if call["monitor"]["compact"] == true {
        let compact: Vec<Value> = actual["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                if r.get("error").is_some() {
                    r.clone()
                } else if r["value"].is_null() {
                    json!({"value":null})
                } else {
                    let mut value = json!({"status":r["value"]["status"]});
                    if let Some(m) = r["value"].get("monitor") {
                        value["monitor"] = m.clone();
                    }
                    json!({"value":value})
                }
            })
            .collect();
        actual = json!({"reviews":reviews,"results":compact});
    }
    let returned = expected.clone();
    // Monitor durations are wall-clock in both implementations; normalize
    // them (in objects and in serialized session metadata) before comparing.
    fn normalize_duration_text(text: &str) -> String {
        let marker = "\"durationMs\":";
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(index) = rest.find(marker) {
            out.push_str(&rest[..index + marker.len()]);
            let number: String = rest[index + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E' | '+'))
                .collect();
            out.push('0');
            rest = &rest[index + marker.len() + number.len()..];
        }
        out.push_str(rest);
        out
    }
    fn normalize_durations(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if let Some(monitor) = map.get_mut("monitor") {
                    normalize_durations(monitor);
                }
                if map.contains_key("durationMs") && map.contains_key("status") {
                    map.insert("durationMs".into(), json!(0));
                }
                for entry in map.values_mut() {
                    normalize_durations(entry);
                }
            }
            Value::Array(values) => {
                // UTF-16 unit arrays (view()-encoded strings, including
                // serialized session metadata) carry durationMs values
                // as text; normalize them after decoding.
                let decoded: Option<String> = values
                    .iter()
                    .map(|v| {
                        v.as_f64().and_then(|n| {
                            if n.fract() == 0.0 && (0.0..=65535.0).contains(&n) {
                                Some(n as u16)
                            } else {
                                None
                            }
                        })
                    })
                    .collect::<Option<Vec<u16>>>()
                    .and_then(|units| String::from_utf16(&units).ok());
                match decoded {
                    Some(text) if text.contains("\"durationMs\":") => {
                        let normalized = normalize_duration_text(&text);
                        *values = normalized
                            .encode_utf16()
                            .map(|u| json!(u32::from(u)))
                            .collect();
                    }
                    _ => values.iter_mut().for_each(normalize_durations),
                }
            }
            Value::String(text) => {
                *text = normalize_duration_text(text);
            }
            _ => {}
        }
    }
    let mut actual = actual;
    let mut expected = expected;
    normalize_durations(&mut actual);
    normalize_durations(&mut expected);
    let actual = numeric(actual);
    let expected = numeric(expected);
    assert!(
        actual == expected,
        "{}",
        first_difference(&actual, &expected, "$")
    );
    returned
}
fn first_difference(a: &Value, b: &Value, path: &str) -> String {
    if let (Some(a), Some(b)) = (a.as_object(), b.as_object()) {
        for key in a.keys().chain(b.keys()) {
            if a.get(key) != b.get(key) {
                return first_difference(
                    a.get(key).unwrap_or(&Value::Null),
                    b.get(key).unwrap_or(&Value::Null),
                    &format!("{path}.{key}"),
                );
            }
        }
    }
    if let (Some(a), Some(b)) = (a.as_array(), b.as_array()) {
        for (index, (x, y)) in a.iter().zip(b).enumerate() {
            if x != y {
                if !(x.is_number() && y.is_number()) {
                    return first_difference(x, y, &format!("{path}[{index}]"));
                }
                // UTF-16 unit arrays: include a decoded context window so
                // string divergences are readable in failure output.
                let units = |values: &[Value]| -> String {
                    let units: Option<Vec<u16>> = values
                        .iter()
                        .map(|v| v.as_f64().map(|n| n as u16))
                        .collect();
                    match units {
                        Some(units) => {
                            let start = index.saturating_sub(30);
                            let end = (index + 30).min(units.len());
                            String::from_utf16_lossy(&units[start..end])
                        }
                        None => String::new(),
                    }
                };
                let context = units(a);
                return format!(
                    "{}[{index}]: native={x}; reference={y} | native context: {context:?} | reference context: {:?}",
                    path,
                    units(b)
                );
            }
        }
    }
    format!("{path}: native={a}; reference={b}")
}
fn goal() -> Value {
    json!({"op":"goal","user":"owner","input":{"goal":"  Finish work 😀  ","criteria":[" First test "," Second test "]}})
}
#[test]
fn measured_checkpoints_match_reference_across_restart_and_scope_changes() {
    compare(json!({"steps":[goal(),
        {"op":"check","user":"owner","input":{"revision":1,"outcome":"continue","summary":"Run","nextMessage":"Review","measurement":{"workId":"suite","unit":"tests","completed":18,"total":32,"milestone":0}}},
        {"op":"restart"},{"op":"get","user":"owner"},
        {"op":"check","user":"owner","input":{"revision":2,"outcome":"continue","summary":"Review","nextMessage":"Inspect","completedMilestones":1}},
        {"op":"check","user":"owner","input":{"revision":3,"outcome":"continue","summary":"Invalid","nextMessage":"Inspect","measurement":{"workId":"suite","unit":"tests","completed":33,"total":32}}},
        {"op":"get","user":"owner"}]}));
}
#[test]
fn lifecycle_revisions_completion_and_manual_resumption_match_reference() {
    compare(
        json!({"steps":[{"op":"get","user":"owner"},goal(),{"op":"instructions","user":"owner"},{"op":"running"},
        {"op":"check","user":"owner","input":{"revision":1,"outcome":"continue","summary":" Progress ","nextMessage":" Inspect result "}},
        {"op":"finish"},{"op":"get","user":"owner"},{"op":"check","user":"owner","input":{"revision":3,"outcome":"waiting","summary":"Need answer"}},
        {"op":"finish"},{"op":"answer","user":"owner","requestId":"question-\"quoted\""},{"op":"restart"},{"op":"get","user":"owner"},
        {"op":"check","user":"owner","input":{"revision":6,"outcome":"complete","summary":" Verified ","evidence":["first pass","second pass"]}},
        {"op":"running"},{"op":"instructions"},{"op":"control","action":"resume","user":"owner"}]}),
    );
}
#[test]
fn stale_checks_pauses_replacements_failures_and_recovery_match_reference() {
    compare(
        json!({"steps":[goal(),{"op":"control","user":"owner","action":"pause"},{"op":"finish"},
        {"op":"answer","user":"owner","requestId":"ignored"},{"op":"control","user":"owner","action":"resume"},
        {"op":"check","user":"owner","input":{"revision":1,"outcome":"complete","summary":"stale","evidence":["old","old"]}},
        goal(),{"op":"finish","cancelled":true},{"op":"control","user":"owner","action":"resume"},
        {"op":"finish","error":"provider failed"},{"op":"get","user":"owner"},{"op":"running"},
        {"op":"control","action":"resume","user":"owner"},{"op":"finish"},{"op":"get","user":"owner"}]}),
    );
}
#[test]
fn stopped_goal_instructions_preserve_error_pause_and_wait_recovery_context() {
    compare(json!({"steps":[
        {"op":"instructions"},goal(),
        {"op":"finish","error":"Workspace is out of credits"},
        {"op":"instructions","user":"owner"},
        {"op":"restart"},{"op":"instructions","user":"owner"},
        {"op":"control","user":"owner","action":"pause"},
        {"op":"instructions","user":"owner"},
        {"op":"control","user":"owner","action":"resume"},
        {"op":"check","user":"owner","input":{"revision":4,"outcome":"waiting","summary":"Need authorized target"}},
        {"op":"instructions","user":"owner"},{"op":"running"}
    ]}));
}
#[test]
fn owner_scope_archival_no_goal_and_metadata_legacy_shapes_match_reference() {
    for metadata in [
        Value::Null,
        json!("broken-json"),
        json!("null"),
        json!("17"),
        json!("[\"kept\",3]"),
        json!("\"😀\""),
        json!("{\"kept\":{\"__proto__\":\"data\"}}"),
    ] {
        compare(
            json!({"sessions":[{"id":"chat","userId":"owner","metadata":metadata},{"id":"archived","userId":"owner","status":"archived"},{"id":"foreign","userId":"foreign"}],
            "steps":[{"op":"get","id":"missing"},{"op":"finish","id":"missing"},{"op":"control","id":"missing","action":"resume"},
                {"op":"goal","id":"archived","user":"owner","input":{"goal":"valid","criteria":["pass"]}},
                {"op":"goal","id":"foreign","user":"owner","input":{"goal":"valid","criteria":["pass"]}},goal(),
                {"op":"get","user":"foreign"},{"op":"control","user":"foreign","action":"pause"},
                {"op":"running"},{"op":"get","user":""},{"op":"get","user":"owner"}]}),
        );
    }
}
#[test]
fn progress_updates_survive_restart_revise_rows_and_do_not_leak_into_new_goals() {
    let mut steps = vec![goal()];
    for index in 1..=6 {
        steps.push(json!({"op":"check","user":"owner","input":{
            "revision":index,"outcome":"continue","summary":format!("  step {index}  "),
            "progressId":format!("batch-{index}"),"nextMessage":"Continue"
        }}));
    }
    steps.extend([
        json!({"op":"restart"}),
        json!({"op":"advance","ms":1000}),
        json!({"op":"check","user":"owner","input":{
            "revision":7,"outcome":"continue","summary":"Updated","progressId":"batch-1","nextMessage":"Next"
        }}),
        json!({"op":"tool","name":"loop.status","context":{"sessionId":"chat","userId":"owner"}}),
        json!({"op":"get","user":"owner"}),
        goal(),
        json!({"op":"get","user":"owner"}),
    ]);
    compare(json!({"steps":steps}));
}

#[test]
fn invalid_goal_schema_and_completion_evidence_match_reference() {
    let inputs = [
        json!({}),
        json!({"goal":null,"criteria":null}),
        json!({"goal":"  ","criteria":[]}),
        json!({"goal":5,"criteria":["",false]}),
        json!({"goal":"x".repeat(8001),"criteria":vec!["p";21]}),
        json!({"goal":"valid","criteria":["😀".repeat(1001)]}),
    ];
    for input in inputs {
        compare(
            json!({"steps":[{"op":"goal","input":input,"user":"owner"},goal(),{"op":"get","user":"owner"}]}),
        );
    }
    for input in [
        json!({"revision":1,"outcome":"other","summary":"progress"}),
        json!({"revision":1,"outcome":"continue","summary":"progress","nextMessage":"next","progressId":"-invalid"}),
        json!({"revision":1,"outcome":"continue","summary":"progress","nextMessage":"next","progressId":"k".repeat(65)}),
        json!({"revision":1,"outcome":"continue","summary":"progress","nextMessage":"next","progressId":null}),
        json!({"revision":1,"outcome":"complete","summary":"ok","nextMessage":17}),
        json!({"revision":1,"outcome":"waiting","summary":"ok","nextMessage":17}),
        json!({"revision":1,"outcome":"continue","summary":"ok","nextMessage":17}),
        json!({"revision":1,"outcome":"continue","summary":"  ","nextMessage":"valid"}),
        json!({"revision":1,"outcome":"continue","summary":"ok","nextMessage":"  "}),
        json!({"revision":1,"outcome":"complete","summary":"ok","evidence":["only one"]}),
        json!({"revision":1,"outcome":"complete","summary":"ok","evidence":["one","  "]}),
        json!({"revision":1,"outcome":"waiting","summary":"ok","evidence":null}),
        json!({"revision":1,"outcome":"waiting","summary":"ok","evidence":[17]}),
        json!({"revision":1,"outcome":"waiting","summary":"ok","evidence":{}}),
        json!({"revision":1,"outcome":"waiting","summary":"x".repeat(8001),"nextMessage":"n".repeat(8001),"evidence":["x".repeat(2001)]}),
    ] {
        compare(
            json!({"steps":[goal(),{"op":"check","user":"owner","input":input},{"op":"get","user":"owner"}]}),
        );
    }
}
#[test]
fn callbacks_and_persistence_partial_failures_match_reference() {
    for call in [
        json!({"broadcastError":"broadcast failed","steps":[goal(),{"op":"get","user":"owner"}]}),
        json!({"wakeError":"wake failed","steps":[goal(),{"op":"get","user":"owner"}]}),
        json!({"steps":[{"op":"sql","sql":"CREATE TRIGGER fail_loop BEFORE UPDATE ON sessions BEGIN SELECT RAISE(ABORT, 'write rejected'); END;"},goal(),{"op":"get","user":"owner"}]}),
    ] {
        compare(call);
    }
}
#[test]
fn utf16_error_cut_and_no_check_recovery_preserve_history() {
    compare(
        json!({"steps":[goal(),{"op":"finish","error":format!("{}😀tail","x".repeat(7999))},{"op":"get","user":"owner"},
        {"op":"restart"},{"op":"control","action":"resume","user":"owner"},{"op":"instructions","user":"owner"}]}),
    );
}
#[test]
fn tool_metadata_and_pause_match_actual_factories() {
    // Both factories expose the same loop-tool surface and metadata.
    let typescript = reference(json!({"op":"nativechatloops.metadata"}));
    assert_eq!(
        loop_tools::metadata().as_array().unwrap(),
        typescript.as_array().unwrap()
    );
    compare(json!({"steps":[
        goal(),
        {"op":"tool","name":"loop.pause","context":{"userId":"owner"},"input":{"revision":0}},
        {"op":"tool","name":"loop.pause","context":{"userId":"owner"},"input":{"revision":1}},
        {"op":"tool","name":"loop.pause","context":{"userId":"owner"},"input":{"revision":2}},
        {"op":"tool","name":"loop.resume","context":{"userId":"owner"}},
        {"op":"tool","name":"loop.pause","context":{"userId":"foreign"},"input":{"revision":3}},
        {"op":"tool","name":"loop.pause","context":{"userId":"owner","threadId":"worker"},"input":{"revision":3}},
        {"op":"get","user":"owner"}
    ]}));
}

#[test]
fn accepted_completion_stops_loop_match_actual_factories() {
    let result = compare_native(json!({"steps":[
        goal(),
        {"op":"tool","name":"loop.check","context":{"userId":"owner"},"input":{"revision":1,"outcome":"complete","summary":"Verified","evidence":["first pass","second pass"]}},
        {"op":"finish","error":"late provider error","cancelled":true},
        {"op":"running"},
        {"op":"get","user":"owner"}
    ]}));
    let completed = &result["results"][1]["value"]["data"];
    assert_eq!(completed["status"], units("completed"));
    assert_eq!(completed["nextMessage"], units(""));
    assert_eq!(result["results"][2]["value"]["status"], units("completed"));
    assert_eq!(
        result["results"][2]["value"]["revision"],
        completed["revision"]
    );
    assert!(result["results"][3]["value"].as_array().unwrap().is_empty());
}

#[test]
fn tool_authentication_matches_actual_factories() {
    let mut steps = vec![];
    for context in [
        json!({}),
        json!({"userId":""}),
        json!({"userId":"owner","threadId":"worker"}),
        json!({"userId":"foreign"}),
        json!({"userId":"owner","threadId":"chat"}),
        json!({"userId":"owner","threadId":""}),
    ] {
        steps.push(json!({"op":"tool","name":"loop.goal","context":context,"input":{"goal":"Fix","criteria":["Pass"]}}));
        steps.push(json!({"op":"tool","name":"loop.status","context":context}));
    }
    steps.extend([json!({"op":"tool","name":"loop.check","context":{"userId":"owner"},"input":{"revision":2,"outcome":"waiting","summary":"wait"}}),
        json!({"op":"control","action":"pause","user":"owner"}),json!({"op":"tool","name":"loop.resume","context":{"userId":"owner"}}),
        json!({"op":"tool","name":"loop.goal","context":{"userId":"owner"},"input":{"goal":"","criteria":[]}}),
        json!({"op":"tool","name":"loop.goal","context":{"userId":"owner"},"input":{"goal":"Fix","criteria":["Pass"],"milestones":["Add a regression test"]}})]);
    compare(json!({"steps":steps}));
}

#[test]
fn persisted_loop_schema_trims_strips_and_rejects_invalid_fields() {
    let valid = json!({"id":"id","goal":"  goal  ","criteria":[" criterion "],"status":"running",
        "iteration":0,"revision":1,"checkedIteration":-1,"summary":"","nextMessage":"","evidence":[],"updatedAt":"","unknown":"stripped"});
    let mut values = vec![
        Value::Null,
        json!("broken"),
        json!({"loop":valid}),
        json!([valid.clone()]),
        json!({"loop":null}),
        json!({"loop":[valid.clone()]}),
    ];
    for key in [
        "id",
        "goal",
        "criteria",
        "status",
        "iteration",
        "revision",
        "checkedIteration",
        "summary",
        "nextMessage",
        "evidence",
        "updatedAt",
    ] {
        for replacement in [None, Some(Value::Null), Some(json!(false))] {
            let mut state = valid.clone();
            if let Some(value) = replacement {
                state[key] = value;
            } else {
                state.as_object_mut().unwrap().remove(key);
            }
            values.push(json!({"loop":state}));
        }
    }
    for (key, value) in [
        ("id", json!("")),
        ("goal", json!(" \u{feff}\t")),
        ("goal", json!("x".repeat(8001))),
        ("criteria", json!([])),
        ("criteria", json!([""])),
        ("criteria", json!(vec!["pass"; 21])),
        ("iteration", json!(-1)),
        ("iteration", json!(1.1)),
        ("revision", json!(1e20)),
        ("checkedIteration", json!(-2)),
        ("status", json!("other")),
        ("summary", json!("x".repeat(8001))),
        ("evidence", json!([""])),
        ("evidence", json!([17])),
        ("evidence", json!(vec!["x"; 21])),
    ] {
        let mut state = valid.clone();
        state[key] = value;
        values.push(json!({"loop":state}));
    }
    let raw = json!({"loop":valid})
        .to_string()
        .replace("\"summary\":\"\"", "\"summary\":\"\\ud83d\"");
    values.push(json!(raw));
    for batch in values.chunks(4) {
        let expected = reference(json!({"op":"nativechatloops.read","values":batch}));
        let actual = Value::Array(
            batch
                .iter()
                .map(|metadata| {
                    let raw = metadata
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| metadata.to_string());
                    optional(chat_loops::read_chat_loop(Some(&raw)))
                })
                .collect(),
        );
        assert_eq!(numeric(actual), numeric(expected), "{batch:?}");
    }
}
#[tokio::test]
async fn bounded_worker_persists_loop_across_database_close_and_reopen() {
    use jait_gateway::db::worker::DatabaseWorker;
    use jait_gateway::services::sessions::CreateSession;
    use std::num::NonZeroU16;
    let directory = root()
        .join(".jait/artifacts/gateway-rust/chat-loops/reopen")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("state.sqlite");
    let connection = rusqlite::Connection::open(&path).unwrap();
    db::migrate_database(&connection).unwrap();
    let worker = DatabaseWorker::new(connection, NonZeroU16::new(2).unwrap()).unwrap();
    let (session_id, goal_id) = worker
        .run(|db| {
            let session = SessionService::new(db).create(CreateSession {
                user_id: Some("owner".into()),
                ..Default::default()
            })?;
            let service = ChatLoopService::new(db, LoopRuntime::default());
            let state = service
                .goal(
                    &session.id,
                    Some(&json!("durable goal")),
                    Some(&json!(["evidence"])),
                    Some("owner"),
                )
                .map_err(std::io::Error::other)?;
            Ok((session.id, state.id.0))
        })
        .await
        .unwrap();
    worker.shutdown().await.unwrap();
    let connection = rusqlite::Connection::open(path).unwrap();
    let service = ChatLoopService::new(&connection, LoopRuntime::default());
    let restored = service.get(&session_id, Some("owner")).unwrap().unwrap();
    assert_eq!(restored.id.0, goal_id);
    assert_eq!(restored.status, "running");
    assert!(service.get(&session_id, Some("foreign")).unwrap().is_none());
    assert_eq!(service.running().unwrap().len(), 1);
}

#[test]
fn deterministic_turn_budgets_and_resume_match_reference() {
    let mut steps = vec![goal()];
    for _ in 0..3 {
        steps.push(json!({"op":"finish"}));
    }
    steps.push(json!({"op":"get","user":"owner"}));
    steps.push(json!({"op":"control","action":"resume","user":"owner"}));
    for turn in 0..2 {
        steps.push(json!({"op":"check","user":"owner","input":{"revision":5+turn*2,"outcome":"continue","summary":format!("verified step {turn}"),"nextMessage":"verify next"}}));
        steps.push(json!({"op":"finish"}));
    }
    steps.push(json!({"op":"get","user":"owner"}));
    compare(json!({"steps":steps}));
    // Seed boundary states to keep the exact trace under the driver byte limit.
    for start in [0, 17] {
        let metadata = json!({"loop":{"id":"boundary","goal":"goal","criteria":["criterion"],"status":"running","iteration":start+48,"revision":1,"checkedIteration":start+47,"summary":"previous","nextMessage":"next","evidence":[],"budgetStartIteration":start,"updatedAt":"now"}}).to_string();
        compare(
            json!({"sessions":[{"id":"chat","userId":"owner","metadata":metadata}],"steps":[
                {"op":"check","user":"owner","input":{"revision":1,"outcome":"continue","summary":"verified","nextMessage":"verify next"}},
                {"op":"finish"},{"op":"get","user":"owner"},
                {"op":"check","user":"owner","input":{"revision":3,"outcome":"continue","summary":"verified again","nextMessage":"verify next"}},
                {"op":"finish"},{"op":"get","user":"owner"}
            ]}),
        );
    }
}

#[test]
fn disabled_monitor_stalls_and_waiting_match_reference() {
    let mut steps = vec![goal()];
    for turn in 0..4 {
        steps.push(json!({"op":"tool","name":"loop.check","context":{"userId":"owner"},"input":{"revision":1+turn*2,"outcome":"continue","summary":"same checkpoint","nextMessage":"verify actual results","evidence":["same evidence"]}}));
        if turn < 3 {
            steps.push(json!({"op":"finish"}));
        }
    }
    steps.push(json!({"op":"instructions","user":"owner"}));
    steps.push(json!({"op":"control","action":"resume","user":"owner"}));
    steps.push(json!({"op":"tool","name":"loop.check","context":{"userId":"owner"},"input":{"revision":9,"outcome":"waiting","summary":"need answer"}}));
    compare(json!({"steps":steps}));
}

#[test]
fn persisted_monitor_metadata_and_bounds_match_shared_schema() {
    for model in [json!("model"), json!("m".repeat(201)), json!(null)] {
        let metadata = json!({"loop":{"id":"saved","goal":"goal","criteria":["criterion"],"status":"running","iteration":4,"revision":2,"checkedIteration":3,"summary":"progress","nextMessage":"next","evidence":[],"updatedAt":"now","budgetStartIteration":1,"stalledChecks":2,"uncheckedTurns":1,"monitor":{"status":"rejected","model":model,"reviewedRevision":1,"reviewedAt":"then","criteriaPassed":[false],"progress":"stalled","reason":"missing evidence","unknown":"strip"}}}).to_string();
        compare(
            json!({"sessions":[{"id":"chat","userId":"owner","metadata":metadata}],"steps":[{"op":"get","user":"owner"},{"op":"instructions","user":"owner"},{"op":"control","action":"resume","user":"owner"}]}),
        );
    }
}

// Differential monitor contracts run the same decisions through the native
// service and live TypeScript service with controlled model results.
#[allow(clippy::too_many_arguments)]
fn run_monitored(
    service: &ChatLoopService<'_>,
    id: &str,
    user: Option<&str>,
    input: &Value,
    step: &Value,
    call: &Value,
    executor: &tokio::runtime::Runtime,
    reviews: &mut Vec<Value>,
    index: &mut usize,
) -> Result<ChatLoop, String> {
    let prepared = service.prepare_review(id, input, user)?;
    let keys: std::collections::HashMap<String, String> = call["monitor"]["keys"]
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let reviewed = executor.block_on(prepared.review_with(Some(&keys), |state, questions| {
        reviews.push(json!({"state":serde_json::from_str::<Value>(&state).unwrap(),"questions":questions,"hasDeadline":true}));
        if step["during"] == "pause" {service.control(id,"pause",user).unwrap();}
        if step["during"] == "replace" {service.goal(id,Some(&json!("Replacement goal")),Some(&json!(["Replacement criterion"])),user).unwrap();}
        let response = call["monitor"]["responses"].get(*index).cloned(); *index += 1;
        async move {
            match response {
                Some(v) if v.get("error").is_none() => Ok(v),
                _ => Err("Missing fixture verdict".into()),
            }
        }
    }));
    service.commit_review(reviewed)
}
fn monitor_verdict(passed: bool, progress: bool) -> Value {
    json!({"model":"contract-monitor","answers":{
        "progress":{"type":"choice","choice":if progress {"progress"} else {"stalled"},"confidence":0.95},
        "criterion_0":{"type":"choice","choice":if passed {"passed"} else {"unverified"},"confidence":0.95},
        "criterion_1":{"type":"choice","choice":if passed {"passed"} else {"unverified"},"confidence":0.95}
    }})
}
fn monitor_check(revision: u64, outcome: &str) -> Value {
    json!({"op":"monitored","user":"owner","input":{"revision":revision,"outcome":outcome,"summary":format!("Checkpoint {revision}"),"evidence":["Test exit 0","Build exit 0"],"nextMessage":"Inspect results"}})
}
fn monitor_reference(steps: Vec<Value>, responses: Vec<Value>) -> Value {
    compare_native(
        json!({"op":"nativechatloops.sequence","monitor":{"keys":{"SYSTEM_ONE_API_KEY":"fixture-secret"},"responses":responses},"steps":steps}),
    )
}
fn checkpoint(result: &Value, index: usize) -> &Value {
    &result["results"][index]["value"]
}
#[test]
fn monitor_acceptance_requires_supported_confident_verdict_for_each_criterion() {
    for mode in ["rejected", "uncertain", "missing", "accepted"] {
        let mut verdict = monitor_verdict(mode != "rejected", true);
        if mode == "uncertain" {
            verdict["answers"]["criterion_1"]["confidence"] = json!(0.79);
        }
        if mode == "missing" {
            verdict["answers"]
                .as_object_mut()
                .unwrap()
                .remove("criterion_1");
        }
        let result = monitor_reference(vec![goal(), monitor_check(1, "complete")], vec![verdict]);
        let state = checkpoint(&result, 1);
        let expected = if mode == "accepted" {
            "completed"
        } else {
            "running"
        };
        assert_eq!(state["status"], units(expected), "{mode}");
        assert_eq!(
            state["monitor"]["status"],
            units(if mode == "accepted" {
                "accepted"
            } else {
                "rejected"
            })
        );
        assert_eq!(state["monitor"]["reviewedRevision"], 1);
        assert_eq!(state["monitor"]["model"], units("contract-monitor"));
        assert!(
            result["reviews"][0]["questions"]
                .get("criterion_1")
                .is_some()
        );
        assert_eq!(result["reviews"][0]["hasDeadline"], true);
    }
}
#[test]
fn monitor_failures_pause_and_do_not_publish_provider_errors() {
    let result = monitor_reference(
        vec![goal(), monitor_check(1, "complete")],
        vec![json!({"error":"private credential failure"})],
    );
    // An unavailable review leaves completion unconfirmed; the loop
    // keeps running instead of pausing.
    assert_eq!(checkpoint(&result, 1)["status"], units("running"));
    assert_eq!(
        checkpoint(&result, 1)["monitor"]["status"],
        units("unavailable")
    );
    assert!(!result.to_string().contains("private credential failure"));
}
#[test]
fn monitor_redacts_credentials_before_model_boundary() {
    let mut check = monitor_check(1, "complete");
    check["input"]["summary"] =
        json!("fixture-secret Bearer other-secret https://user:password@example.com");
    let result = monitor_reference(vec![goal(), check], vec![monitor_verdict(true, true)]);
    let state = result["reviews"][0]["state"].to_string();
    for secret in ["fixture-secret", "other-secret", "user:password"] {
        assert!(!state.contains(secret));
    }
    assert!(state.contains("[REDACTED]"));
}
#[test]
fn monitor_pending_review_cannot_overwrite_pause_or_replacement() {
    for action in ["pause", "replace"] {
        let mut check = monitor_check(1, "complete");
        check["during"] = json!(action);
        let result = monitor_reference(
            vec![goal(), check, json!({"op":"get","user":"owner"})],
            vec![monitor_verdict(true, true)],
        );
        assert!(
            result["results"][1]["error"]
                .as_str()
                .unwrap()
                .contains("changed")
        );
        let state = checkpoint(&result, 2);
        assert!(state.get("monitor").is_none());
        assert_eq!(
            state["status"],
            units(if action == "pause" {
                "paused"
            } else {
                "running"
            })
        );
        if action == "replace" {
            assert_eq!(state["goal"], units("Replacement goal"));
        }
    }
}
#[test]
fn monitor_stalls_pause_and_explicit_resume_resets_budget() {
    let result = monitor_reference(
        vec![
            goal(),
            monitor_check(1, "continue"),
            json!({"op":"finish"}),
            monitor_check(3, "continue"),
            json!({"op":"finish"}),
            monitor_check(5, "continue"),
            json!({"op":"finish"}),
            json!({"op":"control","action":"resume","user":"owner"}),
        ],
        vec![monitor_verdict(false, false); 3],
    );
    // Stalled checks accumulate without pausing; only repeated
    // identical completion attempts pause automatic retries.
    assert_eq!(checkpoint(&result, 5)["status"], units("running"));
    assert_eq!(checkpoint(&result, 5)["stalledChecks"], 3);
    assert_eq!(checkpoint(&result, 7)["status"], units("running"));
    assert_eq!(checkpoint(&result, 7)["stalledChecks"], 0);
    assert_eq!(checkpoint(&result, 7)["budgetStartIteration"], 3);
}
#[test]
fn monitor_waiting_and_oversized_state_skip_model_review() {
    // The harness never raises a pending blocking question, so a waiting
    // outcome is rejected by both implementations before any review.
    let waiting = monitor_reference(vec![goal(), monitor_check(1, "waiting")], vec![]);
    assert_eq!(
        waiting["results"][1]["error"],
        json!("Waiting requires a pending user.ask Q&A request in this chat")
    );
    assert!(waiting["reviews"].as_array().unwrap().is_empty());
    let large = json!({"op":"goal","user":"owner","input":{"goal":"Fix","criteria":vec!["x".repeat(2000);20]}});
    let mut check = monitor_check(1, "complete");
    check["input"]["evidence"] = json!(vec!["Reported verification"; 20]);
    let result = compare_native(
        json!({"op":"nativechatloops.sequence","monitor":{"compact":true,"keys":{"SYSTEM_ONE_API_KEY":"fixture-secret"},"responses":[]},"steps":[large,check]}),
    );
    // Oversized review state skips the model review (monitor
    // unavailable); completion is unconfirmed but the loop keeps running.
    assert_eq!(checkpoint(&result, 1)["status"], units("running"));
    assert_eq!(
        checkpoint(&result, 1)["monitor"]["status"],
        units("unavailable")
    );
    assert!(result["reviews"].as_array().unwrap().is_empty());
}
#[test]
fn monitor_tool_dispatch_awaits_review_and_persists_verdict_on_restart() {
    let check = monitor_check(1, "complete");
    let result = monitor_reference(
        vec![
            goal(),
            json!({"op":"tool","name":"loop.check","context":{"userId":"owner","apiKeys":{"SYSTEM_ONE_API_KEY":"fixture-secret"}},"input":check["input"]}),
            json!({"op":"restart"}),
            json!({"op":"get","user":"owner"}),
        ],
        vec![monitor_verdict(false, true)],
    );
    assert_eq!(checkpoint(&result, 1)["ok"], true);
    assert_eq!(checkpoint(&result, 1)["data"]["status"], units("running"));
    assert_eq!(
        checkpoint(&result, 3)["monitor"]["status"],
        units("rejected")
    );
    assert_eq!(result["reviews"].as_array().unwrap().len(), 1);
}

struct HeldLoopDecision {
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    request: Mutex<Option<jait_gateway::services::system_one::DecisionRequest>>,
    response: Value,
}
impl jait_gateway::services::system_one::DecisionTransport for HeldLoopDecision {
    fn send<'a>(
        &'a self,
        request: jait_gateway::services::system_one::DecisionRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        jait_gateway::services::system_one::DecisionHttpResponse,
                        String,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            *self.request.lock().unwrap() = Some(request);
            self.entered.notify_one();
            self.release.notified().await;
            Ok(jait_gateway::services::system_one::DecisionHttpResponse {
                status: 200,
                body: Ok(self.response.clone()),
            })
        })
    }
}
#[tokio::test]
async fn composed_monitor_keeps_sql_responsive_and_enforces_cancellation_deadline_and_races() {
    use jait_gateway::{
        db::worker::DatabaseWorker,
        services::{
            sessions::CreateSession,
            system_one::{Cancellation, SystemOne},
        },
        tools::loop_tools::MonitoredLoopTools,
    };
    use std::{collections::HashMap, num::NonZeroU16, time::Duration};
    for mode in [
        "accepted", "rejected", "pause", "replace", "cancel", "deadline",
    ] {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        db::migrate_database(&connection).unwrap();
        let database = DatabaseWorker::new(connection, NonZeroU16::new(4).unwrap()).unwrap();
        let id = database
            .run(|db| {
                let session = SessionService::new(db).create(CreateSession {
                    user_id: Some("owner".into()),
                    ..Default::default()
                })?;
                ChatLoopService::new(db, LoopRuntime::default())
                    .goal(
                        &session.id,
                        Some(&json!("Verify owned work")),
                        Some(&json!(["Test passed", "Build passed"])),
                        Some("owner"),
                    )
                    .map_err(std::io::Error::other)?;
                Ok(session.id)
            })
            .await
            .unwrap();
        let peer = Arc::new(HeldLoopDecision {
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
            request: Mutex::new(None),
            response: if mode == "rejected" {
                json!({"model":"contract-monitor","answers":{
                    "progress":{"type":"choice","choice":"progress","confidence":0.95},
                    "criterion_0":{"type":"choice","choice":"missing","confidence":0.95},
                    "criterion_1":{"type":"choice","choice":"missing","confidence":0.95}
                }})
            } else {
                monitor_verdict(true, true)
            },
        });
        let tools = Arc::new(MonitoredLoopTools::without_gate(
            database.clone(),
            jait_gateway::services::background_command_monitor::BackgroundCommandMonitor::new(),
            LoopRuntime::default(),
            Arc::new(SystemOne::new(peer.clone())),
        ));
        let context = LoopContext {
            session_id: id.clone(),
            user_id: Some("owner".into()),
            thread_id: None,
            api_keys: Some(HashMap::from([
                ("SYSTEM_ONE_API_KEY".into(), "fixture-secret".into()),
                ("SYSTEM_ONE_TIMEOUT_MS".into(), "60000".into()),
            ])),
            ..LoopContext::default()
        };
        // Permission failures must return before the reviewer can see checkpoint data.
        for invalid in [
            LoopContext {
                user_id: None,
                ..context.clone()
            },
            LoopContext {
                thread_id: Some("worker".into()),
                ..context.clone()
            },
            LoopContext {
                user_id: Some("other".into()),
                ..context.clone()
            },
        ] {
            let denied = tools
                .execute(
                    "loop.check",
                    &monitor_check(1, "complete")["input"],
                    &invalid,
                    None,
                )
                .await;
            assert!(!denied.ok);
            assert!(peer.request.lock().unwrap().is_none());
        }
        let cancellation = Cancellation::default();
        let task = tokio::spawn({
            let tools = tools.clone();
            let context = context.clone();
            let signal = cancellation.clone();
            async move {
                tools
                    .execute(
                        "loop.check",
                        &monitor_check(1, "complete")["input"],
                        &context,
                        Some(&signal),
                    )
                    .await
            }
        });
        tokio::time::timeout(Duration::from_secs(1), peer.entered.notified())
            .await
            .unwrap();
        let saved = tokio::time::timeout(
            Duration::from_secs(1),
            database.run({
                let id = id.clone();
                move |db| {
                    Ok(ChatLoopService::new(db, LoopRuntime::default())
                        .get(&id, Some("owner"))
                        .unwrap()
                        .unwrap())
                }
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(saved.status, "running");
        assert!(saved.monitor.is_none());
        match mode {
            "pause" => {
                let session_id = id.clone();
                database
                    .run(move |db| {
                        Ok(ChatLoopService::new(db, LoopRuntime::default()).control(
                            &session_id,
                            "pause",
                            Some("owner"),
                        ))
                    })
                    .await
                    .unwrap()
                    .unwrap();
            }
            "replace" => {
                assert!(
                    tools
                        .execute(
                            "loop.goal",
                            &json!({"goal":"Replacement","criteria":["fresh evidence"]}),
                            &context,
                            None
                        )
                        .await
                        .ok
                );
            }
            "cancel" => cancellation.abort("fixture cancellation with private diagnostic"),
            _ => {}
        }
        if !matches!(mode, "cancel" | "deadline") {
            peer.release.notify_one();
        }
        let result = tokio::time::timeout(Duration::from_secs(6), task)
            .await
            .unwrap()
            .unwrap();
        if matches!(mode, "pause" | "replace") {
            assert!(!result.ok);
            assert!(result.message.contains("changed"));
        } else {
            assert!(result.ok, "{mode}: {}", result.message);
            let state = result.data.unwrap().unwrap();
            let expected = if mode == "accepted" {
                "completed"
            } else {
                "running"
            };
            assert_eq!(state.status, expected);
            if mode == "accepted" {
                assert!(state.next_message.0.is_empty());
                assert_eq!(state.completed_milestones, Some(2));
            }
            assert_eq!(
                state.monitor.unwrap().status,
                match mode {
                    "accepted" => "accepted",
                    "rejected" => "rejected",
                    _ => "unavailable",
                }
            );
            assert!(!String::from_utf16_lossy(&state.summary.0).contains("private diagnostic"));
        }
        database.shutdown().await.unwrap();
    }
}
#[test]
fn monitor_redaction_preserves_ecmascript_whitespace_boundaries_and_overlapping_secrets() {
    let mut check = monitor_check(1, "complete");
    check["input"]["summary"] = json!(
        "key-extended key https://user:password@host Bearer\u{feff}private Bearer\u{85}kept ℬearer public"
    );
    let mut call = json!({"monitor":{"keys":{"SYSTEM_ONE_API_KEY":"fixture-secret","ACCESS_TOKEN":"key-extended","OTHER_SECRET":"keyx"},"responses":[monitor_verdict(true,true)]},"steps":[goal(),check]});
    call["monitor"]["keys"]["SHORT_KEY"] = json!("key-");
    compare(call);
}

#[test]
fn active_instructions_and_progress_review_match_live_typescript() {
    let result = monitor_reference(
        vec![
            goal(),
            json!({"op":"instructions","user":"owner"}),
            monitor_check(1, "continue"),
        ],
        vec![monitor_verdict(true, true)],
    );
    let instructions = &result["results"][1]["value"];
    let text =
        String::from_utf16(&serde_json::from_value::<Vec<u16>>(instructions.clone()).unwrap())
            .unwrap();
    // New goals default to steering "off", so instructions are the
    // free-process text rather than the review-steering text.
    assert!(
        text.contains(
            "Before ending each turn, call loop.check with the revision from loop.status"
        )
    );
    assert!(text.contains("Two unsuccessful completion attempts on the same local source and evidence pause automatic retries"));
    let choices = &result["reviews"][0]["questions"]["progress"]["criteria"];
    assert_eq!(
        choices["progress"],
        "Concrete new progress, including integrated code, a passing focused regression, or a resolved blocker even when the overall completion count is unchanged"
    );
    assert_eq!(
        choices["stalled"],
        "No demonstrated new progress; repeated plans or claims alone do not count"
    );
}

#[test]
fn finish_turn_limit_reasons_preserve_checkpoint_utf16_and_error_precedence() {
    // Current reference finishTurn: unchecked turns and turn count alone
    // no longer pause (only a spent maxTurns budget, a pending blocking
    // question, cancellation, or an error changes status), and the
    // summary is preserved verbatim instead of gaining a pause prefix.
    let review_next = "Review progress against every acceptance criterion. Verify completed work before repeating actions. Decide the next concrete step and continue the goal.";
    for (iteration, checked, unchecked, error, cancelled, status, next) in [
        (2, 1, 2, None, false, "running", review_next),
        (49, 49, 0, None, false, "running", "next"),
        (49, 48, 2, None, true, "paused", review_next),
        (
            49,
            48,
            2,
            Some("provider failed"),
            true,
            "error",
            review_next,
        ),
    ] {
        let summary = format!("{}😀tail", "x".repeat(7900));
        let metadata = json!({"loop":{"id":"saved","goal":"goal","criteria":["criterion"],"status":"running","iteration":iteration,"revision":2,"checkedIteration":checked,"summary":summary,"nextMessage":"next","evidence":[],"updatedAt":"now","uncheckedTurns":unchecked}}).to_string();
        let result = compare_native(
            json!({"sessions":[{"id":"chat","userId":"owner","metadata":metadata}],"steps":[{"op":"finish","error":error,"cancelled":cancelled}]}),
        );
        let state = checkpoint(&result, 0);
        assert_eq!(state["status"], units(status));
        if error.is_some() {
            assert_eq!(state["summary"], units("provider failed"));
        } else {
            assert_eq!(state["summary"], units(&summary));
        }
        assert_eq!(state["nextMessage"], units(next));
    }
}
