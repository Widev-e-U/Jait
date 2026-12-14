//! One serial sweep at startup and each half-hour. Missed ticks are discarded.
use super::INTERVAL;
use crate::{db::worker::DatabaseWorker, services::system_one::Cancellation};
use std::sync::{Arc, Mutex};
use tokio::time::{Instant, interval};

#[derive(Clone, Default)]
pub struct Control {
    current: Arc<Mutex<Option<(String, Cancellation)>>>,
    closed: Cancellation,
}
impl Control {
    pub fn halt(&self, owner: &str) -> usize {
        let active = self.current.lock().expect("self-check");
        if let Some((id, signal)) = active.as_ref()
            && id == owner
            && !signal.is_aborted()
        {
            signal.abort("Agent self-check stopped.");
            return 1;
        }
        0
    }
    pub fn close(&self) {
        self.closed.abort("Gateway closed.");
        if let Some((_, signal)) = self.current.lock().expect("self-check").as_ref() {
            signal.abort("Gateway closed.");
        }
    }
}

pub struct Sweep {
    control: Control,
}
impl Sweep {
    pub(crate) fn with_control(control: Control) -> Self {
        Self { control }
    }
    pub fn new() -> (Self, Control) {
        let control = Control::default();
        (
            Self {
                control: control.clone(),
            },
            control,
        )
    }
    pub async fn run<F: Future<Output = ()>>(
        self,
        db: DatabaseWorker,
        check: impl FnMut(String, String, Cancellation) -> F,
    ) {
        self.schedule(
            || async {
                match db
                    .run(|db| {
                        let mut stmt =
                            db.prepare("SELECT user_id,id FROM persona_agents ORDER BY id")?;
                        Ok(stmt
                            .query_map([], |r| {
                                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                            })?
                            .collect::<rusqlite::Result<Vec<_>>>()?)
                    })
                    .await
                {
                    Ok(rows) => rows,
                    Err(_) => {
                        eprintln!("Could not load agents for periodic checks");
                        Vec::new()
                    }
                }
            },
            check,
        )
        .await
    }
    async fn schedule<L: Future<Output = Vec<(String, String)>>, F: Future<Output = ()>>(
        self,
        mut list: impl FnMut() -> L,
        mut check: impl FnMut(String, String, Cancellation) -> F,
    ) {
        let period_ms = std::env::var("JAIT_PERSONA_SELF_CHECK_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or_else(|| INTERVAL.as_millis() as u64);
        let mut ticks = interval(std::time::Duration::from_millis(period_ms));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut ready = None;
        loop {
            let tick = tokio::select! {biased; _=self.control.closed.cancelled()=>return,t=ticks.tick()=>t};
            if ready.is_some_and(|at: Instant| tick < at) {
                continue;
            }
            for (owner, agent) in list().await {
                let signal = Cancellation::default();
                {
                    let mut current = self.control.current.lock().expect("self-check");
                    if self.control.closed.is_aborted() {
                        return;
                    }
                    *current = Some((owner.clone(), signal.clone()));
                }
                check(owner, agent, signal).await;
                self.control.current.lock().expect("self-check").take();
            }
            ready = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn persona_self_check_runs_at_start_skips_overlap_and_halts_by_owner() {
        let (sweep, control) = Sweep::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(sweep.schedule(
            || async { vec![("owner".into(), "agent".into())] },
            move |_, _, signal| {
                tx.send(()).unwrap();
                async move {
                    signal.cancelled().await;
                }
            },
        ));
        tokio::task::yield_now().await;
        rx.try_recv().unwrap();
        tokio::time::advance(INTERVAL + std::time::Duration::from_secs(1)).await;
        assert_eq!(control.halt("other"), 0);
        assert_eq!(control.halt("owner"), 1);
        assert_eq!(control.halt("owner"), 0);
        tokio::task::yield_now().await;
        assert!(rx.try_recv().is_err());
        tokio::time::advance(INTERVAL).await;
        tokio::task::yield_now().await;
        rx.try_recv().unwrap();
        control.close();
        task.await.unwrap();
        assert_eq!(control.halt("owner"), 0);
    }
}
