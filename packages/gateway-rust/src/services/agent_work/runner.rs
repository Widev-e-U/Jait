//! One task owns the refresh and all private turns. No detached request can
//! publish a checkpoint after this task is dropped.
use super::*;
use futures_util::stream::{FuturesUnordered, StreamExt};

const PARALLEL_TURNS: usize = 4;
const DAY: i64 = 86_400_000;
const FAILURE: &str = "Source, model or checkpoint unavailable. Check access and retry.";

struct TurnCancellation(ProcessCancellation);
impl Drop for TurnCancellation {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct Completion {
    answer: String,
    local: Value,
    external: Value,
}

async fn read_current(worker: &DatabaseWorker, work: &Work) -> Option<Value> {
    let w = work.clone();
    worker
        .run(move |db| {
            let now = default_clock()();
            if !current(db, &w, now)? {
                return Ok(None);
            }
            Ok(Some(evidence(db, &w, now)?))
        })
        .await
        .ok()
        .flatten()
}

async fn request(
    worker: &DatabaseWorker,
    work: &Work,
    stop: &ProcessCancellation,
    source: impl Fn() -> Option<Value>,
    send: impl AsyncFnOnce(&ResolvedJaitLlmConfig, &str, &ProcessCancellation) -> Result<String, String>,
) -> Option<Completion> {
    let local = read_current(worker, work).await?;
    let external = source()?;
    let cancel = TurnCancellation(ProcessCancellation::default());
    let unchanged =
        async || Some(read_current(worker, work).await? == local && source()? == external);
    let request = async {
        let llm = resolve_model(worker, work.user.clone(), work.model.clone())
            .await
            .ok()?;
        // A pause, revocation or source edit can commit while settings are queued.
        if !unchanged().await? || stop.is_cancelled() {
            return None;
        }
        let input = prompt(
            work,
            if external.is_null() {
                &local
            } else {
                &external
            },
        );
        send(&llm, &input, &cancel.0).await.ok()
    };
    let answer = {
        tokio::pin!(request);
        loop {
            tokio::select! {
                biased;
                _ = stop.wait_cancelled() => return None,
                result = &mut request => break result?,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {
                    if !unchanged().await? {
                        return None;
                    }
                }
            }
        }
    };
    Some(Completion {
        answer,
        local,
        external,
    })
}

async fn execute(
    worker: &DatabaseWorker,
    sources: &Sources,
    stop: &ProcessCancellation,
    work: Work,
) {
    let result = tokio::time::timeout(
        Duration::from_secs(90),
        request(
            worker,
            &work,
            stop,
            || sources.evidence(&work),
            async |llm, input, cancel| {
                submit(llm, &work.thread, &SQL["instruction"], input, cancel).await
            },
        ),
    )
    .await
    .ok()
    .flatten();
    let stopped = stop.clone();
    let sources = sources.clone();
    let saved = worker
        .run_mut(move |db| {
            if stopped.is_cancelled() {
                return Ok(());
            }
            let now = default_clock()();
            if let Some(done) = result {
                // Validate inside the same immediate transaction as handoffs and
                // the checkpoint. A changed or removed source fails closed.
                if finish_checked(db, &work, &done.answer, now, |db| {
                    Ok(!stopped.is_cancelled()
                        && sources.evidence(&work).as_ref() == Some(&done.external)
                        && evidence(db, &work, default_clock()()).ok().as_ref()
                            == Some(&done.local))
                })? {
                    return Ok(());
                }
            }
            if !stopped.is_cancelled() {
                db.execute(
                    &SQL["fail"],
                    params![FAILURE, now, now, work.id, work.generation, now],
                )?;
            }
            Ok(())
        })
        .await;
    if saved.is_err() {
        eprintln!("Could not checkpoint private agent work");
    }
}

fn cleanup(db: &mut Connection, now: i64) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(&SQL["cleanup"], [now - 30 * DAY])?;
    tx.execute(&SQL["cleanupUsage"], [now.div_euclid(DAY) - 30])?;
    tx.commit()
}

pub(crate) async fn agent_responsibility_runner(
    worker: DatabaseWorker,
    stop: ProcessCancellation,
    sources: Sources,
) {
    let mut ticks = tokio::time::interval(Duration::from_secs(2));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut cleanup_at = 0;
    let mut active = FuturesUnordered::new();
    let mut refresh = FuturesUnordered::new();
    let mut warm = false;
    loop {
        tokio::select! {
            biased;
            _=stop.wait_cancelled()=> break,
            Some(())=active.next(),if !active.is_empty()=>{},
            Some(())=refresh.next(),if !refresh.is_empty()=>{warm=true;},
            _=ticks.tick()=>{
                if refresh.is_empty() {
                    refresh.push(sources.sync(&worker,&stop));
                }
                let now=default_clock()();
                if now>=cleanup_at {
                    if worker.run_mut(move|db|Ok(cleanup(db,now)?)).await.is_err() {
                        eprintln!("Could not clean up expired responsibility records");
                        continue;
                    }
                    cleanup_at=now+3_600_000;
                }
                let available=if warm { SOURCES } else { INTERNAL_SOURCES };
                while active.len()<PARALLEL_TURNS && !stop.is_cancelled() {
                    let stopped=stop.clone();
                    match worker.run_mut(move |db|{
                        if stopped.is_cancelled(){return Ok(None);}
                        Ok(claim_from(db,default_clock()(),available)?)
                    }).await {
                        Ok(Some(work))=>active.push(execute(&worker,&sources,&stop,work)),
                        Ok(None)=>break,
                        Err(_)=> {
                            eprintln!("Could not claim private agent work");
                            break;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pending_reminder(change: &str) -> (DatabaseWorker, Work) {
        let mut db = super::super::contract_tests::team();
        let now = default_clock()();
        db.execute_batch(
            r#"
            UPDATE persona_agents SET data=json_set(data,'$.model','fixture') WHERE id='manager';
            INSERT INTO reminders(id,user_id,content,created_at,updated_at)
                VALUES('r','owner','Before','now','now');
        "#,
        )
        .unwrap();
        db.execute(
            &SQL["create"],
            params![
                "sub",
                "owner",
                "manager",
                "reminder",
                "r",
                json!({"purpose":"Watch","source":"reminder","resource":"r","dailyRuns":8,
                   "leadMinutes":30,"peers":[]})
                .to_string(),
                now,
                None::<String>
            ],
        )
        .unwrap();
        db.execute(
            "UPDATE reminders SET content='Private reminder' WHERE id='r'",
            [],
        )
        .unwrap();
        let work = claim(&mut db, default_clock()() + 1000).unwrap().unwrap();
        // The first settings lookup inserts defaults. Commit the change inside that
        // lookup, after admission and before the worker hands the settings back.
        db.execute_batch(&format!(
            "CREATE TEMP TRIGGER during_settings AFTER INSERT ON user_settings
            BEGIN UPDATE user_settings SET jait_backend='ollama' WHERE user_id=NEW.user_id;
            {change} END;"
        ))
        .unwrap();
        (
            DatabaseWorker::new(db, 8.try_into().unwrap()).unwrap(),
            work,
        )
    }

    #[tokio::test]
    async fn responsibility_dispatch_checks_permissions_and_evidence_after_settings() {
        for change in [
            "",
            "UPDATE agent_subscriptions SET paused=1;",
            "UPDATE user_settings SET disabled_tools='[\"memory.search\"]';",
            "UPDATE agent_work SET generation=generation+1;",
            "UPDATE agent_work SET lease_ms=0;",
            "UPDATE agent_work SET note_revision=note_revision+1;",
            "UPDATE agent_subscriptions SET revision=revision+1;",
            "UPDATE persona_agents SET updated_at='v2' WHERE id='manager';",
            "UPDATE reminders SET content='Changed';",
            "SELECT RAISE(ABORT,'Private failure');",
        ] {
            let (worker, work) = pending_reminder(change);
            let stop = ProcessCancellation::default();
            let mut calls = 0;
            let result = request(
                &worker,
                &work,
                &stop,
                || Some(Value::Null),
                async |llm, input, cancel| {
                    calls += 1;
                    assert_eq!(llm.openai_model, "fixture");
                    assert!(!cancel.is_cancelled());
                    assert_eq!(
                        serde_json::from_str::<Value>(input).unwrap()["evidence"],
                        "Private reminder"
                    );
                    Ok("answer".into())
                },
            )
            .await;
            assert_eq!(calls, usize::from(change.is_empty()), "{change}");
            assert_eq!(
                result.map(|v| v.answer),
                change.is_empty().then(|| "answer".to_string()),
                "{change}"
            );
        }
    }

    #[tokio::test]
    async fn responsibility_dispatch_checks_connector_and_stop_at_handoff() {
        for case in ["changed", "missing", "stopped"] {
            let (worker, work) = pending_reminder("");
            let stop = ProcessCancellation::default();
            let reads = std::cell::Cell::new(0);
            let result = request(
                &worker,
                &work,
                &stop,
                || {
                    reads.set(reads.get() + 1);
                    if reads.get() > 1 {
                        match case {
                            "changed" => return Some(json!("replacement")),
                            "missing" => return None,
                            _ => stop.cancel(),
                        }
                    }
                    Some(json!("original"))
                },
                async |_, _, _| panic!("stale prompt reached provider"),
            )
            .await;
            assert!(result.is_none());
            assert!(reads.get() >= 2);
        }
    }

    #[test]
    fn cleanup_preserves_pending_events_and_recent_usage() {
        let (mut db, w) = super::super::contract_tests::initial();
        let now = 1_800_000_000_000 + 31 * DAY;
        db.execute(
            "INSERT INTO agent_usage(agent_id,day,runs) VALUES ('recent',?,2)",
            [now / DAY],
        )
        .unwrap();
        cleanup(&mut db, now).unwrap();
        let count = |db: &Connection| {
            db.query_row("SELECT count(*) FROM agent_events", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        assert_eq!(count(&db), 1);
        let agents = db
            .prepare("SELECT agent_id FROM agent_usage")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(agents, ["recent"]);
        db.execute("UPDATE agent_work SET state='done' WHERE id=?", [w.id])
            .unwrap();
        cleanup(&mut db, now).unwrap();
        assert_eq!(count(&db), 0);
    }
}
