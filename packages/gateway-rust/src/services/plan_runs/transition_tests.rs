//! Dispatch contract with the live reference scheduler and a migrated in-memory database.
use super::{plan_worker_selection_tests::saved_worker_run, *};

fn reference_cases() -> Value {
    let output = std::process::Command::new("bun")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["-e", r#"
          import {selectDispatch,computeDependencyChanges} from '../gateway/src/services/orchestration/scheduler.ts';
          const task = (taskId, order, priority, state, reads, writes, inFlight) =>
            ({taskId,order,priority,state,claims:{reads,writes},inFlight});
          const dispatch = [
            {}, {limit:1}, {priority:10}, {priority:-1}, {halted:true},
            {state:'running'}, {state:'verifying'}, {state:'verifying',limit:1},
            {state:'interrupted',inFlight:true}, {inFlight:true},
            {readA:['src'],readB:['src/a']}, {writeA:['src'],readB:['src/a']},
            {readA:['src/a'],writeB:['src']}, {writeA:['src'],writeB:['src/a']},
            {writeA:['src'],writeB:['src2']}, {writeA:['src'],writeB:['src/a'],priority:9},
            {state:'verifying',writeA:['src'],writeB:['src/a']},
            {state:'interrupted',inFlight:true,writeA:['src'],readB:['src/b']},
            {state:'interrupted',inFlight:true,limit:1}
          ].map(({limit=2,priority=0,state='ready',halted=false,inFlight=false,
                   readA=[],writeA=[],readB=[],writeB=[]}) => {
            const tasks = [task('produce',0,0,state,readA,writeA,inFlight),
                           task('independent',2,priority,'ready',readB,writeB,false)];
            return {tasks,limit,halted,expected:selectDispatch({tasks,maxWorkers:limit,halted}).start};
          });
          const dependencies = [];
          for(const state of ['passed','running','verifying','failed','cancelled','interrupted','blocked','ready','pending']) {
            for(const current of ['pending','blocked','running','interrupted','passed','ready','cancelled','failed','verifying']) {
              const nodes = [{taskId:'produce',state,dependsOn:[]},
                             {taskId:'dependent',state:current,dependsOn:['produce']},
                             {taskId:'independent',state:'pending',dependsOn:['dependent']}];
              dependencies.push({state,current,changes:computeDependencyChanges(nodes,nodes.map(t=>t.taskId))});
            }
          }
          console.log(JSON.stringify({dispatch,dependencies}));
        "#])
        .output().expect("Bun is required for the plan reference contract");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn fixture_definition(db: &Connection, run: &str) -> Value {
    let raw: String = db
        .query_row(
            "SELECT definition FROM orchestration_runs WHERE id=?1",
            [run],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn passed() -> TextOutcome {
    TextOutcome::Passed {
        report: json!({"summary":"checked"}),
        verification: vec![json!({"ok":true})],
    }
}

#[test]
fn successful_settlement_requires_both_edges_and_current_attempt() {
    let (db, run, _) = saved_worker_run();
    db.execute_batch(
        "CREATE TEMP TABLE edges(old_state TEXT,new_state TEXT);
        CREATE TEMP TRIGGER capture_edges AFTER UPDATE OF state ON orchestration_task_runs
        WHEN NEW.task_id = 'produce' BEGIN
          INSERT INTO edges VALUES(OLD.state,NEW.state);
        END;",
    )
    .unwrap();
    let store = PlanRunStore(&db);
    let attempt = store
        .claim_text_attempt(&mut quota::DispatchBudget::default(), &[])
        .unwrap()
        .unwrap();
    db.execute(
        "UPDATE orchestration_attempts SET state='interrupted' WHERE id=?1",
        [&attempt.id],
    )
    .unwrap();
    assert!(!store.finish_text_attempt(&attempt, passed()).unwrap());
    assert_eq!(
        store.get("owner", &run).unwrap().unwrap()["tasks"][0]["state"],
        "running"
    );
    db.execute(
        "UPDATE orchestration_attempts SET state='running' WHERE id=?1",
        [&attempt.id],
    )
    .unwrap();
    assert!(store.finish_text_attempt(&attempt, passed()).unwrap());
    assert!(!store.finish_text_attempt(&attempt, passed()).unwrap());
    let edges: Vec<String> = db
        .prepare("SELECT old_state || ' -> ' || new_state FROM edges ORDER BY rowid")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        edges,
        [
            "ready -> running",
            "running -> verifying",
            "verifying -> passed"
        ]
    );
    let view = store.get("owner", &run).unwrap().unwrap();
    assert_eq!(view["tasks"][1]["state"], "ready");
    assert_eq!(view["tasks"][0]["attemptCount"], 1);
}

#[test]
fn recovery_during_verification_requires_inspection_and_rejects_late_reports() {
    let (db, run, _) = saved_worker_run();
    let store = PlanRunStore(&db);
    let attempt = store
        .claim_text_attempt(&mut quota::DispatchBudget::default(), &[])
        .unwrap()
        .unwrap();
    db.execute(
        "UPDATE orchestration_task_runs SET state='verifying' WHERE current_attempt_id=?1",
        [&attempt.id],
    )
    .unwrap();
    db.execute(
        "UPDATE orchestration_attempts SET state='verifying' WHERE id=?1",
        [&attempt.id],
    )
    .unwrap();
    store.recover_interrupted("fixture-restart").unwrap();
    assert!(!store.finish_text_attempt(&attempt, passed()).unwrap());
    let view = store.get("owner", &run).unwrap().unwrap();
    assert_eq!(view["status"], "interrupted");
    assert_eq!(view["tasks"][0]["state"], "interrupted");
    assert_eq!(view["tasks"][1]["state"], "pending");
    assert!(view["tasks"][0]["result"].is_null());
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn claims_match_typescript_with_concurrent_workers_and_held_resources() {
    let cases = reference_cases();
    let cases = cases["dispatch"].as_array().unwrap();
    assert_eq!(cases.len(), 19);
    for case in cases {
        let (db, run, _) = saved_worker_run();
        let store = PlanRunStore(&db);
        let mut definition = fixture_definition(&db, &run);
        let mut in_flight = Vec::new();
        for (index, task) in [(0, &case["tasks"][0]), (2, &case["tasks"][1])] {
            let id = task["taskId"].as_str().unwrap();
            assert_eq!(definition["tasks"][index]["id"], id);
            definition["tasks"][index]["priority"] = task["priority"].clone();
            definition["tasks"][index]["claims"] = task["claims"].clone();
            db.execute(
                "UPDATE orchestration_task_runs SET state=?3 WHERE run_id=?1 AND task_id=?2",
                params![run, id, task["state"].as_str().unwrap()],
            )
            .unwrap();
            if task["inFlight"] == true {
                in_flight.push((run.clone(), id.to_owned()));
            }
        }
        db.execute(
            "UPDATE orchestration_runs SET definition=?2,max_workers=?3 WHERE id=?1",
            params![run, definition.to_string(), case["limit"].as_i64().unwrap()],
        )
        .unwrap();
        if case["halted"] == true {
            AgentControlService::new(&db, &now)
                .persist_halt("owner", None)
                .unwrap();
        }
        let mut selected = Vec::new();
        let mut budget = quota::DispatchBudget::default();
        for _ in 0..3 {
            let Some(attempt) = store.claim_text_attempt(&mut budget, &in_flight).unwrap() else {
                break;
            };
            selected.push(attempt.task.id.clone());
        }
        assert_eq!(json!(selected), case["expected"], "{case}");
    }
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn dependencies_match_typescript_for_all_state_pairs_in_a_chain() {
    let cases = reference_cases();
    let cases = cases["dependencies"].as_array().unwrap();
    assert_eq!(cases.len(), 81);
    let (mut db, run, _) = saved_worker_run();
    let mut definition = fixture_definition(&db, &run);
    definition["tasks"][2]["dependsOn"] = json!(["dependent"]);
    let tasks = dispatch_tasks(&definition).unwrap();
    for case in cases {
        let tx = db.transaction().unwrap();
        let mut expected =
            json!({"produce":case["state"],"dependent":case["current"],"independent":"pending"});
        for (id, state) in expected.as_object().unwrap() {
            tx.execute(
                "UPDATE orchestration_task_runs SET state=?3 WHERE run_id=?1 AND task_id=?2",
                params![run, id, state.as_str().unwrap()],
            )
            .unwrap();
        }
        for change in case["changes"].as_array().unwrap() {
            let id = change["taskId"].as_str().unwrap();
            assert_eq!(expected[id], change["from"]);
            expected[id] = change["to"].clone();
        }
        reconcile_dependencies(&tx, &run, &tasks, &definition, "now").unwrap();
        for (id, want) in expected.as_object().unwrap() {
            let state: String = tx
                .query_row(
                    "SELECT state FROM orchestration_task_runs WHERE run_id=?1 AND task_id=?2",
                    params![run, id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(state, want.as_str().unwrap(), "{id} {case}");
        }
        tx.rollback().unwrap();
    }
}
