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
    sources: &Sources,
    worker: &DatabaseWorker,
    work: &Work,
    stop: &ProcessCancellation,
) -> Option<Completion> {
    let local = read_current(worker, work).await?;
    let external = sources.evidence(work)?;
    let input = prompt(
        work,
        if external.is_null() {
            &local
        } else {
            &external
        },
    );
    let cancel = TurnCancellation(ProcessCancellation::default());
    let request = complete(
        worker,
        work.user.clone(),
        work.model.clone(),
        &work.thread,
        &SQL["instruction"],
        &input,
        &cancel.0,
    );
    tokio::pin!(request);
    loop {
        tokio::select! {
            biased;
            _ = stop.wait_cancelled() => return None,
            result = &mut request => return Some(Completion {answer:result.ok()?,local,external}),
            _ = tokio::time::sleep(Duration::from_millis(500)) => {
                if read_current(worker,work).await? != local || sources.evidence(work)? != external {
                    return None;
                }
            }
        }
    }
}

async fn execute(
    worker: &DatabaseWorker,
    sources: &Sources,
    stop: &ProcessCancellation,
    work: Work,
) {
    let result = tokio::time::timeout(
        Duration::from_secs(90),
        request(sources, worker, &work, stop),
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
