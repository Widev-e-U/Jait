//! Bounded blocking workers for password work. Prefer the first idle worker so
//! sequential requests can reuse its CPU locality and allocator state.

use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, mpsc},
    thread,
};
use tokio::sync::{Semaphore, oneshot};

type Job = Box<dyn FnOnce() + Send>;

struct WorkerSlot {
    available: Arc<Semaphore>,
    sender: Option<mpsc::SyncSender<Job>>,
}

impl WorkerSlot {
    fn new() -> Self {
        Self {
            available: Arc::new(Semaphore::new(1)),
            sender: None,
        }
    }

    fn send(&mut self, job: Job) -> io::Result<()> {
        let sender = match &self.sender {
            Some(sender) => sender,
            None => {
                let (sender, jobs) = mpsc::sync_channel::<Job>(1);
                thread::Builder::new()
                    .name("jait-password".into())
                    .spawn(move || {
                        while let Ok(job) = jobs.recv() {
                            let _ = catch_unwind(AssertUnwindSafe(job));
                        }
                    })?;
                self.sender.insert(sender)
            }
        };
        if sender.try_send(job).is_err() {
            self.sender = None;
            return Err(io::Error::other("password worker unavailable"));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct PasswordWorkers {
    // Dropping the senders closes admission and lets the workers finish admitted jobs.
    slots: Arc<Mutex<Option<[WorkerSlot; 2]>>>,
}

impl PasswordWorkers {
    pub(super) fn new() -> Self {
        Self {
            slots: Arc::new(Mutex::new(Some([WorkerSlot::new(), WorkerSlot::new()]))),
        }
    }

    pub(super) async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce() -> T + Send + 'static,
    ) -> io::Result<T> {
        let (reply, result) = oneshot::channel();
        {
            let mut slots = self.slots.lock().unwrap_or_else(|error| error.into_inner());
            let slots = slots.as_mut().ok_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "password workers closed")
            })?;
            let (slot, permit) = slots
                .iter_mut()
                .find_map(|slot| {
                    let permit = slot.available.clone().try_acquire_owned().ok()?;
                    Some((slot, permit))
                })
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::WouldBlock, "password workers busy")
                })?;
            slot.send(Box::new(move || {
                let output = operation();
                drop(permit);
                let _ = reply.send(output);
            }))?;
        }
        result
            .await
            .map_err(|_| io::Error::other("password worker failed"))
    }

    pub(super) fn close(&self) {
        self.slots
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sequential_work_reuses_one_thread_and_shutdown_rejects_work() {
        let workers = PasswordWorkers::new();
        let current = || thread::current().id();
        assert_eq!(
            workers.run(current).await.unwrap(),
            workers.run(current).await.unwrap()
        );
        workers.close();
        assert_eq!(
            workers.run(current).await.unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[tokio::test]
    async fn cancelled_request_keeps_its_slot_until_password_work_finishes() {
        let workers = PasswordWorkers::new();
        let mut releases = Vec::new();
        for _ in 0..2 {
            let (started, running) = oneshot::channel();
            let (release, wait) = mpsc::channel();
            let pool = workers.clone();
            let request = tokio::spawn(async move {
                pool.run(move || {
                    started.send(()).unwrap();
                    wait.recv().unwrap();
                })
                .await
            });
            running.await.unwrap();
            request.abort();
            releases.push(release);
        }
        assert_eq!(
            workers.run(|| ()).await.unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        for release in releases {
            release.send(()).unwrap();
        }
    }
}
