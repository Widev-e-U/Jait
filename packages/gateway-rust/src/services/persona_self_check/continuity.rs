//! Deterministic clock and decision stand-ins. No gateway, external account
//! or live team is needed to exercise restarts and competing consumers.
use super::project::tests::fixture;
use super::*;
use std::{
    num::NonZeroU16,
    sync::atomic::{AtomicI64, AtomicUsize},
};

const NOW: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;

fn roster(count: usize) -> Connection {
    let db = fixture();
    db.execute_batch("UPDATE persona_agents SET data=json_set(data,'$.paused',json('true'))")
        .unwrap();
    // Give each test agent a separate active goal and a future routine review.
    for index in 0..count {
        let agent = format!("worker-{index:03}");
        let room = format!("room-{index:03}");
        db.execute("INSERT INTO persona_agents SELECT ?1,user_id,json_remove(data,'$.paused','$.reportsToId'),updated_at
            FROM persona_agents WHERE id='a'",[&agent]).unwrap();
        db.execute("INSERT INTO team_rooms SELECT ?1,user_id,?2,json_set(data,'$.id',?1,'$.rootAgentId',?2,
            '$.goal.milestones[0].ownerId',?2,'$.goal.milestones[1].ownerId',?2) FROM team_rooms WHERE id='room'",
            params![room,agent]).unwrap();
        db.execute("INSERT INTO agent_project_reviews(user_id,agent_id,room_id,goal_revision,token,reason,due_ms)
            VALUES('u',?1,?2,2,?1,'review',?3)", params![agent,room,NOW+MINUTE]).unwrap();
    }
    db
}

fn service(
    worker: DatabaseWorker,
    now: Arc<AtomicI64>,
    calls: Arc<AtomicUsize>,
) -> PersonaSelfCheck {
    let mut runner = PersonaSelfCheck::new(worker).with_decider(Arc::new(move |_, state, _| {
        assert!(state.contains("Ship the fix"));
        calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { SelfCheckChoice::Idle })
    }));
    runner.clock = Arc::new(move || now.load(Ordering::SeqCst));
    runner
}

#[tokio::test]
async fn seven_future_reviews_reconcile_once_then_run_at_the_stored_deadline() {
    let worker = DatabaseWorker::new(roster(7), NonZeroU16::new(32).unwrap()).unwrap();
    let now = Arc::new(AtomicI64::new(NOW));
    let calls = Arc::new(AtomicUsize::new(0));
    let runner = service(worker.clone(), now.clone(), calls.clone());
    runner.sweep().await;
    assert_eq!(calls.load(Ordering::SeqCst), 7);
    let next = worker
        .run(|db| {
            for i in 0..7 {
                let recent = history(db, "u", &format!("worker-{i:03}"))?;
                assert_eq!(recent.len(), 1);
                assert_eq!(recent[0]["trigger"], "gateway startup");
                assert!(recent[0]["reviewAt"].as_i64().unwrap() > NOW);
                assert!(recent[0]["durationMs"].is_number());
            }
            Ok(
                db.query_row("SELECT min(due_ms) FROM agent_project_reviews", [], |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .await
        .unwrap();
    now.store(next - 1, Ordering::SeqCst);
    runner.sweep().await;
    runner.drain_reviews().await;
    assert_eq!(calls.load(Ordering::SeqCst), 7);
    now.store(next, Ordering::SeqCst);
    tokio::join!(runner.drain_reviews(), runner.sweep());
    runner.drain_reviews().await;
    assert_eq!(calls.load(Ordering::SeqCst), 14);
    worker
        .run(|db| {
            let latest = &history(db, "u", "worker-000")?[0];
            assert_eq!(latest["trigger"], "project review");
            assert_eq!(latest["lateMs"], 0);
            assert_eq!(
                db.query_row("SELECT count(*) FROM agent_threads", [], |r| r
                    .get::<_, i64>(0))?,
                1
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_hundred_due_agents_share_bounded_decisions_without_blocking_interactive_reads() {
    let db = roster(100);
    db.execute("UPDATE agent_project_reviews SET due_ms=?1",[NOW]).unwrap();
    let worker = DatabaseWorker::new(db, NonZeroU16::new(32).unwrap()).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let high = peak.clone();
    let ready = Arc::new(tokio::sync::Notify::new());
    let entered = ready.clone();
    let pause = Arc::new(tokio::sync::Notify::new());
    let resume = pause.clone();
    let mut runner = PersonaSelfCheck::new(worker.clone()).with_decider(Arc::new(move |_, state, _| {
        assert!(state.contains("Ship the fix"));
        let index = counted.fetch_add(1, Ordering::SeqCst);
        let active = active.clone();
        let high = high.clone();
        let entered = entered.clone();
        let resume = resume.clone();
        Box::pin(async move {
            let running = active.fetch_add(1,Ordering::SeqCst)+1;
            high.fetch_max(running,Ordering::SeqCst);
            if index == 0 {
                entered.notify_one();
                resume.notified().await;
            }
            tokio::task::yield_now().await;
            active.fetch_sub(1,Ordering::SeqCst);
            SelfCheckChoice::Idle
        })
    }));
    runner.clock = Arc::new(||NOW);
    let limit = runner.background.decisions.available_permits();
    let started = std::time::Instant::now();
    let read = async {
        ready.notified().await;
        let start = std::time::Instant::now();
        worker.run(|db| {
            assert!(db.prepare("SELECT 1 FROM persona_agents WHERE id='worker-099'")?.exists([])?);
            Ok(())
        }).await.unwrap();
        pause.notify_one();
        start.elapsed()
    };
    let (_,latency) = tokio::time::timeout(Duration::from_secs(60),async {tokio::join!(runner.sweep(),read)}).await.unwrap();
    let elapsed = started.elapsed();
    let maximum = peak.load(Ordering::SeqCst);
    eprintln!("Measured 100 startup reviews {elapsed:?}, interactive read {latency:?}, peak {maximum} of {limit}");
    assert_eq!(calls.load(Ordering::SeqCst),100);
    assert!((1..=limit).contains(&maximum));
    runner.drain_reviews().await;
    assert_eq!(calls.load(Ordering::SeqCst),100);
}

#[test]
fn a_thousand_duplicate_events_do_not_revoke_a_claim_or_queue_a_second_decision() {
    let db=fixture();
    let signal=coordination::Goal{db:&db,user:"u",room:"room",revision:2,now:NOW};
    assert!(signal.signal("a","dependency","1","updated",None).unwrap());
    let ticket=scheduler::for_agent(&db,"u","a").unwrap().unwrap();
    let token=scheduler::claim(&db,&ticket,NOW,false).unwrap().unwrap();
    let writes = db.total_changes();
    let mut latencies = Vec::new();
    for _ in 0..1000 {
        let start=std::time::Instant::now();
        assert!(!signal.signal("a","dependency","1","updated",None).unwrap());
        latencies.push(start.elapsed());
    }
    latencies.sort_unstable();
    eprintln!("Measured 1000 duplicate events, p95 {:?}",latencies[949]);
    assert_eq!(db.total_changes(),writes);
    assert_eq!(read_review(&db,"a").token,token);
    assert!(scheduler::window(&db,NOW).unwrap().0.is_empty());
    assert_eq!(db.query_row("SELECT count(*) FROM agent_goal_signals",[],|row| row.get::<_,i64>(0)).unwrap(),1);
}

#[tokio::test]
async fn an_idle_day_after_startup_does_not_invoke_a_model() {
    let db=fixture();
    db.execute("UPDATE team_rooms SET data=json_set(data,'$.goal.status','completed')",[]).unwrap();
    let worker=DatabaseWorker::new(db,NonZeroU16::new(16).unwrap()).unwrap();
    let now=Arc::new(AtomicI64::new(NOW));
    let calls=Arc::new(AtomicUsize::new(0));
    let counted=calls.clone();
    let mut runner=PersonaSelfCheck::new(worker).with_decider(Arc::new(move |_,_,_|{
        counted.fetch_add(1,Ordering::SeqCst);
        Box::pin(async {SelfCheckChoice::Idle})
    }));
    let time=now.clone();
    runner.clock=Arc::new(move|| time.load(Ordering::SeqCst));
    runner.sweep().await;
    let initial=calls.load(Ordering::SeqCst);
    for _ in 0..48 {
        now.fetch_add(30*MINUTE,Ordering::SeqCst);
        runner.sweep().await;
        runner.drain_reviews().await;
    }
    assert_eq!(calls.load(Ordering::SeqCst),initial);
}

#[test]
fn inspection_shows_current_owner_state_without_private_or_internal_fields() {
    let db=fixture();
    db.execute_batch("INSERT INTO agent_subscriptions(id,user_id,agent_id,source,resource,rule,created_ms) VALUES('s','u','a','calendar','private calendar','private rule',1);
        INSERT INTO agent_source_cursors VALUES('u','calendar','private calendar','private cursor',2,'private explanation');
        UPDATE team_rooms SET data=json_set(data,'$.goal.milestones[0].dependsOn',json_array(1));").unwrap();
    let later=default_clock()()+MINUTE;
    reviews::replace(&db,"u","a","room",2,"follow-up",later).unwrap();
    let token=read_review(&db,"a").token;
    let views=review_states(&db,"u",None).unwrap();
    let view=&views["a"];
    assert_eq!(view["state"],"waiting");
    assert_eq!(view["responsibility"],"Ship the fix");
    assert_eq!(view["waitingFor"],json!(["Someone else's task"]));
    assert_eq!(view["manager"],"Manager");
    assert_eq!(view["nextReviewAt"],later);
    assert_eq!(view["syncGap"],true);
    assert!(!view.to_string().contains("private"));
    assert!(!view.to_string().contains(&token));
    assert_eq!(views["lead"]["delegated"],1);
    assert!(review_states(&db,"other",None).unwrap().is_empty());
    let raw=crate::services::persona_profiles::select(&db,"a","u").unwrap().unwrap();
    assert!(raw.get("reviewState").is_none());
    db.execute("UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='a'",[]).unwrap();
    let paused=review_states(&db,"u",Some("a")).unwrap();
    assert_eq!(paused.len(),1);
    assert_eq!(paused["a"]["state"],"paused");
    assert!(paused["a"].get("nextReviewAt").is_none());
}

#[test]
fn leases_exclude_a_second_consumer_and_recover_with_a_fresh_token() {
    let db = roster(1);
    let now = NOW + MINUTE;
    let (due, _) = scheduler::window(&db, now).unwrap();
    let first = scheduler::claim(&db, &due[0], now, false).unwrap().unwrap();
    assert!(scheduler::claim(&db, &due[0], now, true).unwrap().is_none());
    assert!(
        scheduler::window(&db, now + scheduler::LEASE_MS - 1)
            .unwrap()
            .0
            .is_empty()
    );
    let again = now + scheduler::LEASE_MS;
    let (due, _) = scheduler::window(&db, again).unwrap();
    assert_eq!(due.len(), 1);
    let second = scheduler::claim(&db, &due[0], again, false)
        .unwrap()
        .unwrap();
    assert_ne!(first, second);
    assert!(
        !scheduler::window(&db, again)
            .unwrap()
            .0
            .iter()
            .any(|t| t.token == first)
    );
}

#[tokio::test]
async fn startup_respects_wait_backoff_halt_pause_and_busy_work() {
    let db = roster(4);
    db.execute_batch(
        "UPDATE agent_project_reviews SET reason='follow-up' WHERE agent_id='worker-000';
        UPDATE agent_project_reviews SET attempts=1 WHERE agent_id='worker-001';
        UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='worker-002';
        UPDATE agent_threads SET status='running',persona_agent_id='worker-003';",
    )
    .unwrap();
    let worker = DatabaseWorker::new(db, NonZeroU16::new(16).unwrap()).unwrap();
    let now = Arc::new(AtomicI64::new(NOW));
    let calls = Arc::new(AtomicUsize::new(0));
    let runner = service(worker.clone(), now.clone(), calls.clone());
    runner.sweep().await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    worker.run(|db| {
        assert_eq!(history(db,"u","worker-000")?[0]["reviewAt"],NOW+MINUTE);
        assert!(db.prepare("SELECT 1 FROM agent_project_reviews WHERE agent_id='worker-001' AND attempts=1 AND token=agent_id")?.exists([])?);
        db.execute("INSERT INTO agent_control(user_id,halted,updated_at) VALUES('u',1,'now')",[])?;
        Ok(())
    }).await.unwrap();
    now.store(NOW + 2 * MINUTE, Ordering::SeqCst);
    runner.drain_reviews().await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn notification_interrupts_sleep_for_an_earlier_deadline() {
    let db = roster(1);
    let worker = DatabaseWorker::new(db, NonZeroU16::new(16).unwrap()).unwrap();
    let signal = Arc::new(tokio::sync::Notify::new());
    let observed = signal.clone();
    let mut runner =
        PersonaSelfCheck::new(worker.clone()).with_decider(Arc::new(move |_, _, _| {
            observed.notify_one();
            Box::pin(async { SelfCheckChoice::WaitHour })
        }));
    runner.clock = Arc::new(|| NOW);
    runner.first_sweep.store(false, Ordering::SeqCst);
    let stop = ProcessCancellation::default();
    let run = runner.run_reviews(stop.clone());
    let earlier = async {
        // Wait until the writer has installed the hook and finished the initial
        // read. Allow the consumer to enter the long timer wait.
        worker.run(|_| Ok(())).await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        worker
            .run(|db| {
                db.execute(
                    "UPDATE agent_project_reviews SET due_ms=?1 WHERE agent_id='worker-000'",
                    [NOW],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), signal.notified())
            .await
            .unwrap();
        stop.cancel();
    };
    tokio::join!(biased; run, earlier);
}


#[tokio::test]
async fn observation_and_a_single_enabled_room_do_not_consume_other_tickets() {
    let worker=DatabaseWorker::new(roster(3),NonZeroU16::new(16).unwrap()).unwrap();
    let now=Arc::new(AtomicI64::new(NOW+MINUTE));
    let calls=Arc::new(AtomicUsize::new(0));
    let mut observer=service(worker.clone(),now.clone(),calls.clone());
    observer.rollout=scheduler::Rollout::parse(Some("observe"));
    observer.sweep().await;
    observer.drain_reviews().await;
    assert_eq!(calls.load(Ordering::SeqCst),0);
    let mut pilot=service(worker.clone(),now,calls.clone());
    pilot.rollout=scheduler::Rollout::parse(Some(" room-002 "));
    pilot.drain_reviews().await;
    assert_eq!(calls.load(Ordering::SeqCst),1);
    worker.run(|db|{
        assert_eq!(db.query_row("SELECT count(*) FROM agent_project_reviews WHERE token=agent_id AND lease_until_ms=0",[],|row|row.get::<_,i64>(0))?,2);
        assert_eq!(history(db,"u","worker-001")?[0]["status"],"observing");
        assert_eq!(history(db,"u","worker-002")?[0]["status"],"idle");
        Ok(())
    }).await.unwrap();
}

#[test]
fn a_new_prerequisite_signals_only_its_dependants_and_preserves_a_provider_retry() {
    use crate::{runtime::team_chat_mount::with_service,services::team_chat::{MilestoneUpdate,TeamSender}};
    let db=fixture();
    let sender:TeamSender=serde_json::from_value(json!({"kind":"user","id":"u","name":"Owner"})).unwrap();
    let update=|criterion,status:&str,list:Option<Vec<usize>>,note:&str| {
        with_service(&db,|svc|svc.update_milestone("u","room",&MilestoneUpdate{
            criterion:Some(criterion),status:Some(status.into()),expected_revision:Some(2),depends_on:list,
            evidence:vec![note.to_owned()],blocked_reason:(status=="blocked").then(||"Waiting on QA".to_string()),
            ..Default::default()
        },&sender)).unwrap()
    };
    update(0,"blocked",Some(vec![1]),"Waiting for checks").unwrap();
    assert!(update(1,"active",Some(vec![0]),"Cycle").is_err());
    assert!(update(0,"active",Some(vec![0]),"Self").is_err());
    assert!(update(1,"active",Some(vec![2]),"Missing").is_err());
    assert!(update(0,"active",Some(vec![1,1]),"Duplicate").is_err());
    reviews::replace(&db,"u","a","room",2,"follow-up",i64::MAX-1000).unwrap();
    update(1,"active",None,"QA started").unwrap();
    let first=read_review(&db,"a");
    assert_eq!(first.reason,"dependency");
    update(1,"active",None,"QA started").unwrap();
    assert_eq!(read_review(&db,"a"),first);
    db.execute_batch("UPDATE agent_project_reviews SET attempts=1,due_ms=9223372036854000000 WHERE agent_id='a'").unwrap();
    update(1,"met",None,"QA passed").unwrap();
    let retry=read_review(&db,"a");
    assert_eq!(retry.token,first.token);
    assert_eq!(retry.attempts,1);
    let project=build_snapshot(&db,"u","a",NOW,0).unwrap().unwrap().project.unwrap();
    assert_eq!(project.evidence["prerequisites"][0]["latestEvidence"],"QA passed");
    update(0,"active",Some(vec![]),"Resumed").unwrap();
    let check=build_snapshot(&db,"u","a",NOW,0).unwrap().unwrap().project.unwrap();
    assert_eq!(check.evidence["prerequisites"],json!([]));
}

fn question() -> Connection {
    let db = fixture();
    db.execute_batch(r#"
        INSERT INTO persona_agents VALUES('peer','u','{"name":"Reviewer","providerId":"jait","reportsToId":"lead"}','now');
        INSERT INTO team_room_messages VALUES ('anchor','room','first','{}'),
          ('message','room','request','{"id":"message","roomId":"room","sender":{"kind":"agent","id":"a","name":"Worker"},"recipientIds":["peer"],"kind":"question","content":"Did the build pass?"}');
        UPDATE team_rooms SET data=json_set(data,'$.goal.verificationAfterId','anchor');
        UPDATE agent_threads SET status='completed',persona_agent_id='peer';
        UPDATE team_room_deliveries SET agent_id='peer',status='running';
    "#).unwrap();
    reviews::replace(&db, "u", "a", "room", 2, "follow-up", i64::MAX - 1000).unwrap();
    db
}

fn read_review(db: &Connection, agent: &str) -> Review {
    Review::read(
        db,
        &build_snapshot(db, "u", agent, NOW, 0).unwrap().unwrap(),
    )
    .unwrap()
    .unwrap()
}

#[test]
fn direct_and_synthesized_answers_wake_only_the_requester_once() {
    for posted in [false, true] {
        let db = question();
        if posted {
            db.execute_batch(r#"INSERT INTO team_room_messages VALUES ('result','room','reply',
            '{"id":"result","roomId":"room","sender":{"kind":"agent","id":"peer","sourceSessionId":"old"},"kind":"verification","recipientIds":[],"parentMessageId":"message","content":"Tests passed."}');"#).unwrap();
        }
        let first = read_review(&db, "a");
        assert!(
            crate::services::thread_recovery::settle(
                &db,
                "delivery",
                "u",
                "old",
                "completed",
                None,
                Some("Tests passed.")
            )
            .unwrap()
        );
        let next = read_review(&db, "a");
        assert_ne!(first.token, next.token);
        assert_eq!(next.reason, "answer");
        assert!(next.due < first.due);
        assert!(answer_received(&db, "u", "delivery").unwrap());
        assert_eq!(read_review(&db, "a"), next);
        assert_eq!(
            db.query_row("SELECT count(*) FROM team_room_deliveries", [], |row| row
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            1
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM agent_project_reviews", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            1
        );
        let asker = build_snapshot(&db, "u", "a", NOW, 0)
            .unwrap()
            .unwrap()
            .project
            .unwrap();
        assert_eq!(asker.evidence["teamSignals"][0]["answer"], "Tests passed.");
        assert_eq!(
            asker.evidence["teamSignals"][0]["question"],
            "Did the build pass?"
        );
        let lead = build_snapshot(&db, "u", "lead", NOW, 0)
            .unwrap()
            .unwrap()
            .project
            .unwrap();
        assert!(!lead.prompt.contains("Tests passed."));
    }
}

#[test]
fn unrelated_stale_or_stopped_answers_do_not_interrupt_a_wait() {
    for change in [
        "UPDATE team_rooms SET data=json_set(data,'$.goal.verificationAfterId','message')",
        "UPDATE team_room_messages SET data=json_set(data,'$.kind','discussion') WHERE id='message'",
        "UPDATE team_room_messages SET data=json_set(data,'$.parentMessageId','other') WHERE id='reply'",
        "UPDATE team_room_messages SET data=json_set(data,'$.sender.id','lead') WHERE id='reply'",
        "UPDATE team_room_messages SET data=json_set(data,'$.recipientIds',json_array('lead')) WHERE id='message'",
        "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='a'",
        "UPDATE team_room_deliveries SET status='cancelled'",
        "UPDATE team_rooms SET data=json_set(data,'$.goal.milestones[0].ownerId','lead')",
    ] {
        let db = question();
        db.execute_batch(r#"UPDATE team_room_deliveries SET status='completed';
           INSERT INTO team_room_messages VALUES ('reply','room','reply',
             '{"id":"reply","roomId":"room","sender":{"kind":"agent","id":"peer","sourceSessionId":"old"},"kind":"result","parentMessageId":"message","content":"Result"}');"#).unwrap();
        db.execute_batch(change).unwrap();
        assert!(!answer_received(&db, "u", "delivery").unwrap(), "{change}");
        assert!(!answer_received(&db, "other", "delivery").unwrap());
        assert!(
            !db.prepare("SELECT 1 FROM agent_goal_signals")
                .unwrap()
                .exists([])
                .unwrap()
        );
        assert!(
            db.prepare("SELECT 1 FROM agent_project_reviews WHERE reason='follow-up'")
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
}

#[test]
fn a_stall_moves_up_the_current_chain_once_without_inheriting_permissions() {
    let db = fixture();
    db.execute_batch(r#"
        INSERT INTO persona_agents VALUES('mid','u','{"name":"Manager","providerId":"jait","reportsToId":"lead"}','now');
        UPDATE persona_agents SET data=json_set(data,'$.reportsToId','mid') WHERE id='a';
    "#).unwrap();
    let snapshot = |id| build_snapshot(&db, "u", id, NOW, 0).unwrap().unwrap();
    let worker = snapshot("a");
    assert_eq!(
        worker.project.as_ref().unwrap().evidence["managerId"],
        "mid"
    );
    assert!(coordination::escalate(&db, &worker, NOW).unwrap());
    let first = read_review(&db, "mid");
    assert_eq!(first.reason, "stall");
    assert!(scheduler::for_agent(&db, "u", "lead").unwrap().is_none());
    assert!(!coordination::escalate(&db, &worker, NOW + 1).unwrap());
    assert_eq!(read_review(&db, "mid"), first);
    let mid = snapshot("mid");
    let role = mid.project.as_ref().unwrap();
    assert_eq!(role.evidence["coordinationOnly"], true);
    assert!(role.assigned_tools.is_none() && role.consent_source.is_none());
    assert!(!role.prompt.contains("Someone else's task"));
    assert!(coordination::escalate(&db, &mid, NOW + 2).unwrap());
    assert_eq!(read_review(&db, "lead").reason, "stall");
    assert!(!coordination::escalate(&db, &snapshot("lead"), NOW + 3).unwrap());
    assert!(coordination::coordinate(&db, &mid, NOW + 4).unwrap());
    assert_eq!(read_review(&db, "a").reason, "coordination");
    assert!(!coordination::coordinate(&db, &mid, NOW + 5).unwrap());
    assert!(!coordination::escalate(&db, &snapshot("a"), NOW + 6).unwrap());
    db.execute_batch(
        "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='mid'",
    )
    .unwrap();
    assert_eq!(snapshot("a").project.unwrap().evidence["managerId"], "lead");
    assert!(coordination::escalate(&db, &snapshot("a"), NOW + 7).unwrap());
    assert_eq!(
        db.query_row("SELECT count(*) FROM agent_threads", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
