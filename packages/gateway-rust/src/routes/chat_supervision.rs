use super::*;
use crate::services::chat_traces::ChatTracesService;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;

fn worker_context(db: &Connection, owner: &str, thread: &str) -> rusqlite::Result<Option<String>> {
    let Some(title) = db
        .query_row(
            "SELECT substr(title,1,512) FROM agent_threads t WHERE t.user_id=?1 AND t.id=?2
             AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id=t.session_id AND s.isolated_context=1)",
            [owner, thread],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    // Never copy raw tool payloads, private reasoning or the worker's grants.
    let mut statement=db.prepare("SELECT kind, substr(summary,1,1500) FROM agent_thread_activities WHERE thread_id=?1 AND kind IN ('message','tool.start','tool.result','tool.error','error','tool.approval') ORDER BY created_at DESC,id DESC LIMIT 40")?;
    let mut lines = statement
        .query_map([thread], |row| {
            Ok(format!(
                "{}: {}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    lines.reverse();
    Ok(Some(format!(
        "Worker snapshot · {title}\nRecent activity summaries (may be incomplete)\n{}",
        lines.join("\n")
    )))
}

pub(super) async fn worker_question(
    State(state): State<ChatRoutes>,
    Path(thread): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&thread) {
        return response(400, json!({"error":"INVALID_THREAD"}));
    }
    let owner = user.id.clone();
    let result=state.auth.with_database(move |db| {
        let tx=db.unchecked_transaction()?;
        let Some(snapshot)=worker_context(&tx,&owner,&thread)? else {return Ok(None)};
        let branch=SessionService::new(&tx).create(crate::services::sessions::CreateSession{
            user_id:Some(owner),name:Some("Question · Worker snapshot".into()),
            metadata:Some(serde_json::Map::from_iter([("branch".into(),json!({"kind":"question","toolFree":true,"threadId":thread}))])),
            ..Default::default()
        })?;
        let message=crate::db::identifiers::uuidv7().to_string();
        tx.execute_batch(crate::runtime::chat_projection::FORK_MESSAGES_SCHEMA)?;
        tx.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES(?1,?2,'assistant',?3,?4)",rusqlite::params![message,branch.id,snapshot,branch.created_at])?;
        tx.execute("INSERT INTO rust_chat_fork_messages(session_id,message_id) VALUES(?1,?2)",[&branch.id,&message])?;
        super::super::sessions::new_audit(&tx,&branch.created_at,&branch.id,"fork")?;
        tx.commit()?;
        Ok(Some(branch))
    }).await;
    match result {
        Ok(Some(branch)) => response(201, json!(branch)),
        Ok(None) => response(404, json!({"error":"NOT_FOUND"})),
        Err(_) => auth::internal_error(),
    }
}

// Native context usage records describe historical requests. Check the originals
// using the same read snapshot as the ownership check and the saved review.
fn check_review_sources(
    db: &Connection,
    session: &str,
    owner: &str,
    requests: &mut [Value],
) -> rusqlite::Result<()> {
    let traces = ChatTracesService::new(db);
    let mut user_messages = HashMap::new();
    let mut attempts = HashMap::new();

    for request in requests {
        let Some(composition) = request["composition"].as_object_mut() else {
            continue;
        };
        for (source_key, message_key) in [
            ("checkpointSource", "firstRetainedMessageId"),
            ("priorUserSource", "messageId"),
        ] {
            let Some(Value::Object(mut source)) = composition.remove(source_key) else {
                continue;
            };
            let available = match source.get(message_key).and_then(Value::as_str) {
                Some(message)
                    if !message.is_empty()
                        && source.get("chatId").and_then(Value::as_str) == Some(session) =>
                {
                    if let Some(&available) = user_messages.get(message) {
                        available
                    } else {
                        let available: bool = db.prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM messages m JOIN sessions s ON s.id=m.session_id
                             WHERE s.id=?1 AND s.user_id=?2 AND m.id=?3 AND m.role='user'
                             AND s.status IS NOT 'deleted')",
                        )?.query_row(params![session, owner, message], |row| row.get(0))?;
                        user_messages.insert(message.to_owned(), available);
                        available
                    }
                }
                _ => false,
            };
            if !available {
                source.remove("chatId");
                source.remove(message_key);
            }
            source.insert("availability".into(), source_availability(available));
            composition.insert(source_key.into(), Value::Object(source));
        }
        if let Some(Value::Array(mut sources)) = composition.remove("toolSources") {
            sources.retain(Value::is_object);
            for source in sources.iter_mut().filter_map(Value::as_object_mut) {
                let trace = source.remove("trace").unwrap_or_default();
                let available = match (
                    trace["chatId"].as_str(),
                    trace["messageId"].as_str(),
                    trace["callId"].as_str(),
                ) {
                    (Some(chat), Some(message), Some(call)) if chat == session => {
                        let key = (message.to_owned(), call.to_owned());
                        if let Some(&available) = attempts.get(&key) {
                            available
                        } else {
                            let available = traces
                                .retained_tool_attempt(session, owner, message, call)?
                                .is_some();
                            attempts.insert(key, available);
                            available
                        }
                    }
                    _ => false,
                };
                if available {
                    source.insert("trace".into(), trace);
                }
                source.insert("availability".into(), source_availability(available));
            }
            composition.insert("toolSources".into(), Value::Array(sources));
        }
    }
    Ok(())
}

fn source_availability(available: bool) -> Value {
    json!(if available {
        "available"
    } else {
        "unavailable"
    })
}

// Read from the same bounded stream as reconnect. Do not return arbitrary stream frames.
fn history(db: &Connection, session: &str, owner: &str) -> rusqlite::Result<Option<Value>> {
    let tx = db.unchecked_transaction()?;
    if SessionService::new(&tx)
        .get(session, Some(owner))?
        .is_none()
    {
        return Ok(None);
    }
    let mut requests = {
        let mut statement=tx.prepare("SELECT json_extract(payload,'$.composition'),json_extract(payload,'$.total'),json_extract(payload,'$.compactedBytes'),json_extract(payload,'$.model'),json_extract(payload,'$.backend'),created_at FROM session_events WHERE session_id=?1 AND type='rust.chat.stream' AND json_valid(payload) AND json_extract(payload,'$.type')='context_usage' AND json_type(payload,'$.composition')='object' ORDER BY log_id DESC LIMIT 100")?;
        statement.query_map([session],|row| {
            let composition=serde_json::from_str::<Value>(&row.get::<_,String>(0)?).unwrap_or_default();
            Ok(json!({"composition":composition,"tokens":row.get::<_,Option<i64>>(1)?,"compactedBytes":row.get::<_,Option<i64>>(2)?,"model":row.get::<_,Option<String>>(3)?,"backend":row.get::<_,Option<String>>(4)?,"at":row.get::<_,i64>(5)?}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?
    };
    requests.reverse();
    check_review_sources(&tx, session, owner, &mut requests)?;
    let state = crate::runtime::chat_store::latest_turn_state(&tx, owner, session)?;
    let recovery = recovery(&tx, session, false)?;
    tx.commit()?;
    Ok(Some(
        json!({"requests":requests,"state":state,"recovery":recovery}),
    ))
}

pub(super) async fn review(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    match state
        .auth
        .with_database(move |db| Ok(history(db, &session, &user.id)?))
        .await
    {
        Ok(Some(data)) => response(200, data),
        Ok(None) => response(404, json!({"error":"NOT_FOUND"})),
        Err(_) => auth::internal_error(),
    }
}

#[cfg(test)]
#[test]
fn supervision_worker_context_is_owned_ordered_and_bounded() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE sessions(id,isolated_context);
         CREATE TABLE agent_threads(id,user_id,title,session_id);
         CREATE TABLE agent_thread_activities(id,thread_id,kind,summary,payload,created_at);
         INSERT INTO sessions VALUES('s',0),('private',1);
         INSERT INTO agent_threads VALUES('t','u','Example','s'),('hidden','u','Private','private');
         INSERT INTO agent_thread_activities VALUES
            (2,'t','message','second','secret',2),
            (1,'t','tool.result','first','secret',1),
            (3,'t','thinking','private','secret',3);",
    )
    .unwrap();
    assert!(worker_context(&db, "u", "hidden").unwrap().is_none());
    assert!(worker_context(&db, "other", "t").unwrap().is_none());
    let text = worker_context(&db, "u", "t").unwrap().unwrap();
    assert!(text.ends_with("tool.result: first\nmessage: second"));
    assert!(!text.contains("secret"));
}

#[cfg(test)]
#[test]
fn supervision_review_retains_only_owned_diagnostics() {
    let db = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
    crate::db::migrate_database(&db).unwrap();
    db.execute_batch("INSERT INTO users (id, username, password_hash, created_at, updated_at) VALUES ('owner','test','fixture','old','old'); INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('s','owner','old','old','active');").unwrap();
    db.execute(
        "INSERT INTO messages(id,session_id,role,content,tool_calls,created_at)
         VALUES('earlier-user','s','user','secret',NULL,'old'),
               ('assistant','s','assistant','secret',?1,'old')",
        [json!([{"callId":"call","result":"secret"}]).to_string()],
    )
    .unwrap();
    for i in 1..=104 {
        let mut event = json!({"type":"context_usage","composition":{"bytes":{"user":32},"largestResults":[]},"total":i,"compactedBytes":0,"content":"secret"});
        if i == 104 {
            event["composition"]["checkpointSource"] = json!({
                "chatId":"s", "firstRetainedMessageId":"earlier-user",
                "selectionReason":"compacted-conversation-history", "estimatedTokens":32,
                "shortened":false,
            });
            event["composition"]["toolSources"] = json!([{
                "trace":{"chatId":"s","messageId":"assistant","callId":"call"},
                "selectionReason":"paired-tool-result",
                "shortened":true,
                "estimatedTokens":32,
            }]);
        }
        db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',?1,'rust.chat.stream',?2,?1)",rusqlite::params![i,event.to_string()]).unwrap();
    }
    assert!(history(&db, "s", "another").unwrap().is_none());
    let data = history(&db, "s", "owner").unwrap().unwrap();
    assert_eq!(data["requests"][0]["tokens"], 5);
    assert_eq!(data["requests"][99]["tokens"], 104);
    assert_eq!(
        data["requests"][99]["composition"]["toolSources"][0]["trace"]["callId"],
        "call"
    );
    assert!(
        data["requests"][0]["composition"]
            .get("toolSources")
            .is_none()
    );
    assert_eq!(
        data["requests"][99]["composition"]["checkpointSource"]["firstRetainedMessageId"],
        "earlier-user"
    );
    assert!(!data.to_string().contains("secret"));
}

// Read the last durable results even if the browser only loaded a page of messages.
// A start without a matching result is unknown after a crash, never proof of success.
fn recovery(db: &Connection, source: &str, worker: bool) -> rusqlite::Result<Value> {
    let sql = if worker {
        "SELECT kind,payload FROM agent_thread_activities WHERE thread_id=?1
         AND kind IN ('tool.start','tool.result','tool.error','todo')
         ORDER BY created_at DESC,id DESC LIMIT 101"
    } else {
        "SELECT json_extract(payload,'$.type'),payload FROM session_events WHERE session_id=?1
         AND type='rust.chat.stream' AND json_valid(payload)
         AND json_extract(payload,'$.type') IN ('tool_start','tool_result','todo_list')
         ORDER BY log_id DESC LIMIT 101"
    };
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([source])?;
    let mut seen = std::collections::HashSet::new();
    let mut settled = std::collections::HashSet::new();
    let mut records = Vec::new();
    let mut todos = None;
    let mut truncated = false;
    let mut remaining = 4 * 1024 * 1024;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        let kind: String = row.get(0)?;
        let Some(payload) = row.get_ref(1)?.as_str_or_null().ok().flatten() else {
            continue;
        };
        if count > 100 || payload.len() > remaining {
            truncated = true;
            break;
        }
        remaining -= payload.len();
        let Ok(event) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
        let data = &event["data"];
        if todos.is_none() && (kind.starts_with("todo") || event["tool"] == "todo") {
            todos = [&event["items"], &event["todoList"], &data["items"]]
                .iter()
                .find_map(|value| value.as_array())
                .map(|items| {
                    items
                        .iter()
                        .take(50)
                        .filter_map(|item| {
                            let title = item["title"]
                                .as_str()?
                                .chars()
                                .take(256)
                                .collect::<String>();
                            Some(json!({"title":title,"done":item["status"]=="completed"}))
                        })
                        .collect::<Vec<_>>()
                });
        }
        let Some(id) = event["call_id"]
            .as_str()
            .or_else(|| event["callId"].as_str())
            .filter(|id| id.len() <= 256)
        else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let execution = data["executionId"].as_str().filter(|s| s.len() <= 256);
        if let Some(execution) = execution
            && !settled.insert(execution.to_owned())
        {
            continue;
        }
        let exit = data["exitCode"].as_i64();
        let outcome = if kind == "tool.error"
            || event["ok"] == false
            || data["timedOut"] == true
            || exit.is_some_and(|code| code != 0)
            || matches!(
                data["status"].as_str(),
                Some("failed" | "cancelled" | "timed_out")
            ) {
            "Failed"
        } else if exit.is_none()
            && (data["yielded"] == true
                || data["isBackground"] == true
                || data["status"] == "running")
        {
            "Outstanding"
        } else if event["ok"] != true
            || (execution.is_some() && exit.is_none() && data["status"] != "completed")
        {
            "Unverified"
        } else {
            "Succeeded"
        };
        let tool = event["tool"]
            .as_str()
            .unwrap_or("operation")
            .chars()
            .take(128)
            .collect::<String>();
        records
            .push(json!({"id":id,"execution":execution,"tool":tool,"outcome":outcome,"exit":exit}));
    }
    let next = if records.iter().any(|r| r["outcome"] == "Outstanding") {
        "Inspect outstanding executions before repeating work."
    } else if records.iter().any(|r| r["outcome"] != "Succeeded") {
        "Check failed or uncertain results before retrying."
    } else {
        "Verify the last change and continue any unfinished tasks."
    };
    Ok(
        json!({"records":records,"todos":todos.unwrap_or_default(),"truncated":truncated,"next":next}),
    )
}

pub(super) async fn worker_review(
    State(state): State<ChatRoutes>,
    Path(thread): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&thread) {
        return response(400, json!({"error":"INVALID_THREAD"}));
    }
    let result = state
        .auth
        .with_database(move |db| {
            let Some((status, session)) = db
                .query_row(
                    "SELECT status,session_id FROM agent_threads WHERE user_id=?1 AND id=?2",
                    [&user.id, &thread],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .optional()?
            else {
                return Ok(None);
            };
            let mut data =
                json!({"state":status,"requests":[],"recovery":recovery(db,&thread,true)?});
            // Only a dedicated worker session can supply worker-specific request metrics.
            if session.as_deref() == Some(thread.as_str())
                && let Some(mut history) = history(db, &thread, &user.id)?
            {
                data["requests"] = history["requests"].take();
            }
            Ok(Some(data))
        })
        .await;
    match result {
        Ok(Some(data)) => response(200, data),
        Ok(None) => response(404, json!({"error":"NOT_FOUND"})),
        Err(_) => auth::internal_error(),
    }
}

#[cfg(test)]
#[test]
fn supervision_checkpoint_reconciles_finished_execution_and_preserves_open_tasks() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE session_events(session_id,type,payload,log_id)")
        .unwrap();
    for (index, event) in [json!({"type":"tool_result","tool":"todo","call_id":"todo","ok":true,"data":{"items":[{"title":"verify","status":"in-progress"}]}}),json!({"type":"tool_result","call_id":"start","ok":true,"data":{"executionId":"e","yielded":true}}),json!({"type":"tool_result","call_id":"inspect","ok":true,"data":{"executionId":"e","exitCode":1}}),json!({"type":"tool_start","call_id":"lost"})].iter().enumerate(){
        db.execute("INSERT INTO session_events VALUES('s','rust.chat.stream',?1,?2)",rusqlite::params![event.to_string(), index as i64]).unwrap();
    }
    let view = recovery(&db, "s", false).unwrap();
    assert_eq!(view["records"].as_array().unwrap().len(), 3);
    assert_eq!(view["records"][0]["outcome"], "Unverified");
    assert_eq!(view["records"][1]["outcome"], "Failed");
    assert_eq!(view["todos"][0]["title"], "verify");
}
