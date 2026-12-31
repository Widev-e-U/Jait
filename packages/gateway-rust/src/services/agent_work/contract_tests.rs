//! Differential tests use the shared schema, SQL and live TypeScript service.
//! Every case gets a fresh in-memory store so failed transactions cannot mask
//! one another or reuse a previous claim.
use super::*;

pub(crate) fn reference() -> &'static Value {
    static REFERENCE: LazyLock<Value> = LazyLock::new(|| {
        let run = std::process::Command::new("bun")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args([
                "--no-env-file",
                "--no-install",
                "tests/fixtures/responsibility-reference.ts",
            ])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        serde_json::from_slice(&run.stdout).unwrap()
    });
    &REFERENCE
}

pub(crate) fn team() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    for agent in ["manager", "scheduler", "accounts"] {
        db.execute(
            "INSERT INTO persona_agents VALUES(?,'owner',?,'v1')",
            params![
                agent,
                json!({"providerId":"jait","reportsToId":(agent!="manager").then_some("manager")})
                    .to_string()
            ],
        )
        .unwrap();
    }
    db.execute_batch("INSERT INTO team_rooms VALUES('room','owner','manager','{}')")
        .unwrap();
    db
}

const NOW: i64 = 1_800_000_000_000;

fn register(db: &Connection, id: &str, source: &str, resource: &str, rule: Value, now: i64) {
    db.execute(
        &SQL["create"],
        params![
            id,
            "owner",
            "manager",
            source,
            resource,
            rule.to_string(),
            now,
            None::<String>
        ],
    )
    .unwrap();
}

fn emit(db: &Connection, revision: &str, now: i64) -> bool {
    db.query_row(
        &SQL["event"],
        params![
            "owner",
            "webhook",
            "sub",
            "meeting",
            revision,
            now,
            None::<i64>,
            0
        ],
        |_| Ok(()),
    )
    .optional()
    .unwrap()
    .is_some()
}

pub(super) fn initial() -> (Connection, Work) {
    let mut db = team();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/contract/agent-work.json"
    ))
    .unwrap();
    assert_eq!(fixture["now"], NOW);
    register(&db, "sub", "webhook", "sub", fixture["rule"].clone(), NOW);
    assert_eq!(
        json!([emit(&db, "first", NOW), emit(&db, "first", NOW)]),
        json!([true, false])
    );
    let first = claim(&mut db, NOW).unwrap().unwrap();
    (db, first)
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn prompts_outcomes_and_atomic_handoffs_match_the_live_service() {
    let expected = reference();
    assert_eq!(expected["inserted"], json!([true, false]));
    let (_, mut w) = initial();
    assert_eq!(
        serde_json::from_str::<Value>(&prompt(&w, &Value::Null)).unwrap(),
        expected["prompt"]
    );
    w.depth = 3;
    assert_eq!(
        serde_json::from_str::<Value>(&prompt(&w, &Value::Null)).unwrap(),
        expected["deep"]
    );
    let outcomes = expected["outcomes"].as_array().unwrap();
    assert_eq!(outcomes.len(), 27);
    for (i, sample) in outcomes.iter().enumerate() {
        let (mut db, w) = initial();
        let ok = finish(&mut db, &w, sample["encoded"].as_str().unwrap(), NOW).unwrap();
        assert_eq!(ok, sample["accepted"].as_bool().unwrap(), "decision {i}");
        let row: Value = db
            .query_row(
                "SELECT state,due_ms,substr(result,1,80),note_revision FROM agent_work WHERE id=?",
                [&w.id],
                |r| {
                    Ok(
                        json!({"state":r.get::<_,String>(0)?,"due":r.get::<_,Option<i64>>(1)?,
                "result":r.get::<_,Option<String>>(2)?,"revision":r.get::<_,i64>(3)?}),
                    )
                },
            )
            .unwrap();
        assert_eq!(row, sample["row"], "checkpoint {i}");
        let children = db
            .prepare("SELECT agent_id,request FROM agent_work WHERE parent_id=? ORDER BY agent_id")
            .unwrap()
            .query_map([&w.id], |r| {
                Ok(json!({"agent":r.get::<_,String>(0)?,"request":r.get::<_,String>(1)?}))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(json!(children), sample["children"], "handoffs {i}");
    }
}

#[test]
fn responsibility_outcome_limits_count_unicode_code_points() {
    let (mut db, w) = initial();
    let result = "😀".repeat(12_000);
    let note = "😀".repeat(4_000);
    let question = "😀".repeat(1_500);
    let valid = json!({
        "result":format!(" {result} "), "note":note,
        "questions":[{"agentId":"scheduler","question":format!(" {question} ")}]
    });
    let too_long = format!("{}e\u{301}", "😀".repeat(1_499));
    for rejected in [
        json!({"note":"","result":format!("{result}x")}),
        json!({"note":format!("{note} "),"result":"ok"}),
        json!({"note":"","result":"ok","questions":[
            {"agentId":"scheduler","question":"First"},
            {"agentId":"accounts","question":too_long}
        ]}),
        json!({"note":"","result":"ok","questions":[
            {"agentId":"unavailable","question":question}
        ]}),
    ] {
        assert!(!finish(&mut db, &w, &rejected.to_string(), NOW).unwrap());
        assert!(current(&db, &w, NOW).unwrap());
        let unchanged: bool = db
            .query_row(
                "SELECT note=?2 AND note_revision=?3 AND result IS NULL
             AND NOT EXISTS(SELECT 1 FROM agent_work WHERE parent_id=?1)
             AND NOT EXISTS(SELECT 1 FROM agent_thread_activities)
             FROM agent_work WHERE id=?1",
                params![w.id, w.note, w.note_revision],
                |r| r.get(0),
            )
            .unwrap();
        assert!(unchanged);
    }
    assert!(finish(&mut db, &w, &valid.to_string(), NOW).unwrap());
    assert!(!finish(&mut db, &w, &valid.to_string(), NOW).unwrap());
    let saved: bool = db
        .query_row(
            "SELECT result=?2 AND note=?3 AND note_revision=?4
         AND (SELECT count(*) FROM agent_work WHERE parent_id=?1)=1
         AND (SELECT request FROM agent_work WHERE parent_id=?1)=?5
         AND (SELECT count(*) FROM agent_thread_activities)=1
         AND (SELECT summary FROM agent_thread_activities)=?6
         FROM agent_work WHERE id=?1",
            params![
                w.id,
                result,
                note,
                w.note_revision + 1,
                question,
                "😀".repeat(250)
            ],
            |r| r.get(0),
        )
        .unwrap();
    assert!(saved);
}

#[test]
fn stale_and_cancelled_completions_cannot_publish_partial_work() {
    let (mut db, old) = initial();
    let later = NOW + 121_000;
    let active = claim(&mut db, later).unwrap().unwrap();
    assert_ne!(old.generation, active.generation);
    let response=json!({"result":"reply","note":"checkpoint","questions":[{"agentId":"scheduler","question":"When?"}]}).to_string();
    assert!(!finish(&mut db, &old, &response, later).unwrap());
    let checks = std::cell::Cell::new(0);
    assert!(
        !finish_checked(&mut db, &active, &response, later, |_| {
            checks.set(checks.get() + 1);
            Ok(checks.get() == 1)
        })
        .unwrap()
    );
    assert_eq!(checks.get(), 2);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM agent_work WHERE parent_id IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM agent_thread_activities", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(current(&db, &active, later).unwrap());
    for i in 0..100 {
        assert!(emit(&db, &i.to_string(), later));
    }
    let waiting = json!({"result":"Later","note":"Next","waitMinutes":10}).to_string();
    assert!(finish(&mut db, &active, &waiting, later).unwrap());
    let follow_up = claim(&mut db, later).unwrap().unwrap();
    assert_eq!(follow_up.changes, 100);
    assert!(finish(&mut db, &follow_up, &waiting, later).unwrap());
    assert!(claim(&mut db, later).unwrap().is_none());
    assert_eq!(
        claim(&mut db, later + 600_000).unwrap().unwrap().id,
        follow_up.id
    );
}

#[test]
fn local_sources_use_captured_ownership_and_never_include_job_output() {
    let mut db = team();
    let now = default_clock()() - 1000;
    db.execute_batch("INSERT INTO sessions(id,user_id,created_at,last_active_at) VALUES
        ('mine','owner','now','now'),('theirs','other','now','now');
        INSERT INTO reminders(id,user_id,content,created_at,updated_at) VALUES('r','owner','Before','now','now');
        INSERT INTO scheduled_jobs(id,user_id,name,cron,tool_name,created_at,updated_at) VALUES('j','owner','job','* * * * *','test','now','now');
        INSERT INTO scheduled_job_runs(id,job_id,started_at) VALUES('run','j','now');").unwrap();
    for (source, resource) in [("memory", "mine"), ("reminder", "r"), ("job", "j")] {
        register(
            &db,
            source,
            source,
            resource,
            json!({"purpose":"Watch","source":source,"resource":resource,
            "dailyRuns":8,"leadMinutes":30,"peers":[]}),
            now,
        );
    }
    db.execute_batch("INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,embedding,created_at,updated_at) VALUES
        ('other','user','Unrelated','agent','theirs','chat','[]','now','now'),
        ('own','user','Approved','agent','mine','chat','[]','now','now');
        UPDATE reminders SET content='Revised' WHERE id='r';
        UPDATE scheduled_job_runs SET status='completed',output='Private output' WHERE id='run';").unwrap();
    let now = default_clock()() + 1000;
    for (source, expected) in [
        ("reminder", "Revised"),
        ("job", "completed"),
        ("memory", "Approved"),
    ] {
        let w = claim_from(&mut db, now, &[source]).unwrap().unwrap();
        assert_eq!(evidence(&db, &w, now).unwrap(), expected);
        if source == "memory" {
            db.execute("DELETE FROM memories WHERE id='own'", [])
                .unwrap();
        }
        let answer = json!({"note":"checked","result":"private"}).to_string();
        assert_eq!(
            finish(&mut db, &w, &answer, now).unwrap(),
            source != "memory"
        );
    }
}
