use super::*;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

fn fixture() -> (Connection, std::path::PathBuf) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("loop-progress-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users(id,username,password_hash,created_at,updated_at)
        VALUES('owner','owner','unused','now','now');",
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions(id,user_id,name,project_path,created_at,last_active_at,status)
        VALUES('chat','owner','test',?1,'now','now','active')",
        [dir.to_str().unwrap()],
    )
    .unwrap();
    (db, dir)
}

fn start(service: &ChatLoopService<'_>, root: &Path, source: &Value) -> ChatLoop {
    service
        .goal_with_progress(
            "chat",
            Some(&json!("Track progress")),
            Some(&json!(["Done"])),
            Some("owner"),
            None,
            Some(root),
            None,
            None,
            None,
            None,
            Some(source),
        )
        .unwrap()
}

fn observed(service: &ChatLoopService<'_>) -> Value {
    let state = service.get("chat", Some("owner")).unwrap().unwrap();
    let snapshot = state.progress_snapshot.unwrap();
    json!([
        snapshot["status"],
        snapshot["sequence"],
        state.measurement,
        state.revision
    ])
}

#[test]
fn file_observation_tracks_replacement_failure_and_recovery_only_for_the_owner() {
    let (db, root) = fixture();
    let count = Arc::new(AtomicUsize::new(0));
    let events = count.clone();
    let runtime = LoopRuntime {
        broadcast: Some(Arc::new(move |owner, event| {
            assert_eq!(owner, "owner");
            assert_eq!(event["type"], "chat.updated");
            assert_eq!(event["sessionId"], "chat");
            events.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })),
        ..LoopRuntime::default()
    };
    let service = ChatLoopService::new(&db, runtime);
    let initial = start(
        &service,
        &root,
        &json!({"type":"file","path":"result.json"}),
    );
    let initial_events = count.load(Ordering::SeqCst);
    assert_eq!(
        observed(&service),
        json!(["error", 1, null, initial.revision])
    );
    let mut tracker = ProgressTracker::default();
    tracker.tick(&service).unwrap();
    assert!(!tracker.watched.contains_key("chat"));
    let path = root.join("result.json");
    for (index, (body, want, seq, completed)) in [
        (
            r#"{"completed":1,"total":3,"unit":"jobs"}"#,
            "current",
            2,
            1,
        ),
        (
            r#"{"completed":1,"total":3,"unit":"jobs"}"#,
            "current",
            2,
            1,
        ),
        (
            r#"{"completed":2,"total":3,"unit":"jobs"}"#,
            "current",
            3,
            2,
        ),
        ("{", "stale", 4, 2),
        (r#"{"completed":4,"total":3,"unit":"jobs"}"#, "stale", 4, 2),
        (
            r#"{"completed":3,"total":3,"unit":"jobs"}"#,
            "current",
            5,
            3,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let staged = root.join("next.json");
        fs::write(&staged, body).unwrap();
        fs::rename(staged, &path).unwrap();
        if index == 0 {
            tracker.last_scan = None;
        }
        tracker.tick(&service).unwrap();
        tracker.tick(&service).unwrap();
        assert_eq!(
            observed(&service),
            json!([want,seq,{"workId":"automatic","completed":completed,"total":3,"unit":"jobs"},initial.revision])
        );
        assert_eq!(count.load(Ordering::SeqCst), initial_events + seq - 1);
    }
    fs::remove_file(&path).unwrap();
    tracker.tick(&service).unwrap();
    assert_eq!(observed(&service)[0], "stale");
    assert!(!tracker.watched.contains_key("chat"));
    fs::write(&path, r#"{"completed":1,"total":5,"unit":"jobs"}"#).unwrap();
    ProgressTracker::default().tick(&service).unwrap();
    assert_eq!(observed(&service)[0], "current");
    assert_eq!(observed(&service)[1], 7);
}

#[test]
fn tracker_detaches_on_pause_remote_scope_and_stop() {
    let (db, root) = fixture();
    let service = ChatLoopService::new(&db, LoopRuntime::default());
    let path = root.join("progress.json");
    fs::write(&path, r#"{"completed":1,"total":3,"unit":"tasks"}"#).unwrap();
    start(
        &service,
        &root,
        &json!({"type":"file","path":"progress.json"}),
    );
    let mut tracker = ProgressTracker::default();
    tracker.tick(&service).unwrap();
    assert!(tracker.watched.contains_key("chat"));
    service.control("chat", "pause", Some("owner")).unwrap();
    let paused = observed(&service);
    fs::write(&path, r#"{"completed":2,"total":3,"unit":"tasks"}"#).unwrap();
    tracker.tick(&service).unwrap();
    assert!(!tracker.watched.contains_key("chat"));
    assert_eq!(observed(&service), paused);
    service.control("chat", "resume", Some("owner")).unwrap();
    tracker.wake("chat");
    tracker.tick(&service).unwrap();
    assert_eq!(observed(&service)[2]["completed"], 2);
    db.execute("UPDATE sessions SET metadata=json_set(metadata,'$.loop.executionNodeId','remote') WHERE id='chat'",[]).unwrap();
    fs::write(&path, r#"{"completed":3,"total":3,"unit":"tasks"}"#).unwrap();
    tracker.tick(&service).unwrap();
    assert_eq!(observed(&service)[0], "stale");
    assert_eq!(observed(&service)[2]["completed"], 2);
    assert!(!tracker.watched.contains_key("chat"));
    db.execute("UPDATE sessions SET project_path='elsewhere', metadata=json_set(metadata,'$.loop.executionNodeId','gateway') WHERE id='chat'",[]).unwrap();
    tracker.last_scan = None;
    tracker.tick(&service).unwrap();
    assert_eq!(observed(&service)[2]["completed"], 2);
    db.execute(
        "UPDATE sessions SET project_path=?1 WHERE id='chat'",
        [root.to_str().unwrap()],
    )
    .unwrap();
    tracker.last_scan = None;
    tracker.tick(&service).unwrap();
    assert_eq!(observed(&service)[2]["completed"], 3);
    service.control("chat", "stop", Some("owner")).unwrap();
    tracker.tick(&service).unwrap();
    assert!(!tracker.watched.contains_key("chat"));
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn observed_values_and_sequence_match_the_live_typescript_observer() {
    let (db, root) = fixture();
    let service = ChatLoopService::new(&db, LoopRuntime::default());
    let source = json!({"type":"json","path":"data.json","collection":"rows","completedWhen":{"done":"yes","kind":"job"},"unit":"jobs"});
    let cases = [
        r#"{"rows":[{"done":"yes","kind":"job"},{"done":"yes"}]}"#,
        r#"{"rows":[{"done":"yes","kind":"job"},{"done":true,"kind":"job"}]}"#,
        r#"{"rows":[]}"#,
        r#"{"rows":[null]}"#,
        r#"{"rows":[{},{"done":"yes","kind":"job"},{}]}"#,
        "{",
    ];
    let output=std::process::Command::new("bun").current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("LOOP_FIXTURE",root.to_str().unwrap())
        .env("LOOP_SOURCE",source.to_string())
        .env("LOOP_BODIES",json!(cases).to_string())
        .args(["-e", r#"
          import {observeProgress} from '../gateway/src/services/loop-progress.ts';
          import {writeFileSync} from 'node:fs';
          const workspaceRoot=process.env.LOOP_FIXTURE;
          const progressSource=JSON.parse(process.env.LOOP_SOURCE);
          let state={workspaceRoot,progressSource};
          const rows=JSON.parse(process.env.LOOP_BODIES).map(body=>{
            writeFileSync(workspaceRoot+'/data.json',body);
            state=observeProgress(state,workspaceRoot);
            return [state.progressSnapshot.status,state.progressSnapshot.sequence,state.measurement];
          });
          console.log(JSON.stringify(rows));
        "#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(expected.as_array().unwrap().len(), cases.len());
    for (index, body) in cases.into_iter().enumerate() {
        fs::write(root.join("data.json"), body).unwrap();
        if index == 0 {
            start(&service, &root, &source);
        } else {
            service.refresh_progress().unwrap();
        }
        let current = observed(&service);
        assert_eq!(
            json!([current[0], current[1], current[2]]),
            expected[index],
            "case {index}"
        );
    }
}
