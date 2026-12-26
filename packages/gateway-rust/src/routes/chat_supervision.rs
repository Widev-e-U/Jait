use super::*;
use rusqlite::{Connection, OptionalExtension};

fn worker_context(db: &Connection, owner: &str, thread: &str) -> rusqlite::Result<Option<String>> {
    let Some(title) = db
        .query_row(
            "SELECT substr(title,1,512) FROM agent_threads WHERE user_id=?1 AND id=?2",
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
            metadata:Some(serde_json::Map::from_iter([("branch".into(),json!({"kind":"question","threadId":thread}))])),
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

// Read from the same bounded stream as reconnect. Do not return arbitrary stream frames.
fn history(db: &Connection, session: &str, owner: &str) -> rusqlite::Result<Option<Value>> {
    if SessionService::new(db).get(session, Some(owner))?.is_none() {
        return Ok(None);
    }
    let mut statement=db.prepare("SELECT json_extract(payload,'$.composition'),json_extract(payload,'$.total'),json_extract(payload,'$.compactedBytes'),json_extract(payload,'$.model'),json_extract(payload,'$.backend'),created_at FROM session_events WHERE session_id=?1 AND type='rust.chat.stream' AND json_valid(payload) AND json_extract(payload,'$.type')='context_usage' AND json_type(payload,'$.composition')='object' ORDER BY log_id DESC LIMIT 100")?;
    let mut requests=statement.query_map([session],|row| {
        let composition=serde_json::from_str::<Value>(&row.get::<_,String>(0)?).unwrap_or_default();
        Ok(json!({"composition":composition,"tokens":row.get::<_,Option<i64>>(1)?,"compactedBytes":row.get::<_,Option<i64>>(2)?,"model":row.get::<_,Option<String>>(3)?,"backend":row.get::<_,Option<String>>(4)?,"at":row.get::<_,i64>(5)?}))
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    requests.reverse();
    let state = crate::runtime::chat_store::latest_turn_state(db, owner, session)?;
    Ok(Some(json!({"requests":requests,"state":state})))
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
    db.execute_batch("CREATE TABLE agent_threads(id,user_id,title); CREATE TABLE agent_thread_activities(id,thread_id,kind,summary,payload,created_at); INSERT INTO agent_threads VALUES('t','u','Example'); INSERT INTO agent_thread_activities VALUES(2,'t','message','second','secret',2),(1,'t','tool.result','first','secret',1),(3,'t','thinking','private','secret',3);").unwrap();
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
    for i in 1..=104 {
        let event=json!({"type":"context_usage","composition":{"bytes":{"user":32},"largestResults":[]},"total":i,"compactedBytes":0,"content":"secret"});
        db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',?1,'rust.chat.stream',?2,?1)",rusqlite::params![i,event.to_string()]).unwrap();
    }
    assert!(history(&db,"s","another").unwrap().is_none());
    let data=history(&db,"s","owner").unwrap().unwrap();
    assert_eq!(data["requests"][0]["tokens"],5);
    assert_eq!(data["requests"][99]["tokens"],104);
    assert!(!data.to_string().contains("secret"));
}
