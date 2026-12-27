//! Shared provider usage requests, success freshness and failure backoff.
use crate::time::{Clock, default_clock};
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared, ready},
};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

pub type RefreshFuture<T> = Shared<BoxFuture<'static, Result<T, Arc<RefreshError>>>>;

#[derive(Debug)]
pub struct RefreshError {
    message: String,
    retry_at_ms: Option<i64>,
}

impl RefreshError {
    pub fn rate_limited(message: String, retry_at_ms: i64) -> Self {
        Self {
            message,
            retry_at_ms: Some(retry_at_ms),
        }
    }

    pub fn from_retry_after(provider: &str, header: Option<&str>, now_ms: i64) -> Self {
        let retry_at_ms = header.and_then(|header| {
            if !header.is_empty() && header.bytes().all(|byte| byte.is_ascii_digit()) {
                let deadline = now_ms as f64 + header.parse::<f64>().ok()? * 1000.0;
                deadline.is_finite().then_some(deadline as i64)
            } else {
                super::subscription_usage_fetchers::js_date_parse(header)
            }
        });
        Self::rate_limited(
            format!("{provider} limited usage requests (HTTP 429). Jait will retry later."),
            retry_at_ms.unwrap_or_default(),
        )
    }

    pub fn retry_at_ms(&self) -> Option<i64> {
        self.retry_at_ms
    }

    pub fn as_str(&self) -> &str {
        &self.message
    }
}

impl From<String> for RefreshError {
    fn from(message: String) -> Self {
        Self {
            message,
            retry_at_ms: None,
        }
    }
}

impl From<&str> for RefreshError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}
pub type FailurePredicate<T> = Arc<dyn Fn(&T) -> bool + Send + Sync>;
pub type RetryDeadline<T> = Arc<dyn Fn(&T) -> Option<i64> + Send + Sync>;
pub struct RefreshOptions<T> {
    pub force: bool,
    pub failed: Option<FailurePredicate<T>>,
    pub retry_at: Option<RetryDeadline<T>>,
}
impl<T> Default for RefreshOptions<T> {
    fn default() -> Self {
        Self {
            force: false,
            failed: None,
            retry_at: None,
        }
    }
}
struct Timing {
    completed_at: Option<i64>,
    next_at: i128,
    failures: u64,
}
struct Entry<T: Clone> {
    future: RefreshFuture<T>,
    timing: Arc<Mutex<Timing>>,
}
pub struct UsageRefreshCache<T: Clone> {
    entries: Mutex<HashMap<String, Entry<T>>>,
    clock: Clock,
    start: Mutex<Option<oneshot::Receiver<()>>>,
}
impl<T: Clone + Send + Sync + 'static> Default for UsageRefreshCache<T> {
    fn default() -> Self {
        Self::new(default_clock())
    }
}
impl<T: Clone + Send + Sync + 'static> UsageRefreshCache<T> {
    pub fn new(clock: Clock) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            clock,
            start: Mutex::new(None),
        }
    }
    /// Existing waiters keep their result. The next caller starts a new refresh.
    pub(crate) fn invalidate(&self, key: &str) {
        self.entries.lock().unwrap().remove(key);
    }

    /// Starts a request inside Tokio even when every returned waiter is dropped.
    /// Reuses active/throttled requests. Loader and predicate must not panic.
    pub fn run<F, Fut>(&self, key: &str, load: F, options: RefreshOptions<T>) -> RefreshFuture<T>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, RefreshError>> + Send + 'static,
    {
        let now = (self.clock)();
        let mut entries = self.entries.lock().unwrap();
        let previous = entries.get(key);
        if let Some(previous) = previous {
            let timing = previous.timing.lock().unwrap();
            if timing.completed_at.is_none() || (i128::from(now) < timing.next_at && !options.force)
            {
                return previous.future.clone();
            }
        }
        if previous.is_none() && entries.len() >= 1000 {
            entries.retain(|_, entry| {
                let t = entry.timing.lock().unwrap();
                t.completed_at.is_none() || t.next_at > i128::from(now)
            });
            if entries.len() >= 1000 {
                return ready(Err(Arc::new(
                    "Usage refresh capacity reached; try again later.".into(),
                )))
                .boxed()
                .shared();
            }
        }
        let failures = entries
            .get(key)
            .map(|entry| entry.timing.lock().unwrap().failures)
            .unwrap_or(0);
        let timing = Arc::new(Mutex::new(Timing {
            completed_at: None,
            next_at: i128::MAX,
            failures,
        }));
        let (send, receive) = oneshot::channel();
        let future = async move {
            receive
                .await
                .unwrap_or_else(|_| Err(Arc::new("Usage refresh worker cancelled".into())))
        }
        .boxed()
        .shared();
        entries.insert(
            key.into(),
            Entry {
                future: future.clone(),
                timing: timing.clone(),
            },
        );
        let clock = self.clock.clone();
        let (started, next_start) = oneshot::channel();
        let previous_start = self.start.lock().unwrap().replace(next_start);
        tokio::spawn(async move {
            if let Some(previous) = previous_start {
                let _ = previous.await;
            }
            let mut loader = Box::pin(load());
            // Promise callbacks enter in run order. Release the next callback
            // after this future's initial poll, allowing all pending I/O to overlap.
            let first = futures_util::future::poll_fn(|cx| {
                std::task::Poll::Ready(loader.as_mut().poll(cx))
            })
            .await;
            let _ = started.send(());
            let result = match first {
                std::task::Poll::Ready(result) => result,
                std::task::Poll::Pending => loader.await,
            };
            let (failed, retry_at) = match &result {
                Ok(value) => (
                    options.failed.as_ref().is_some_and(|f| f(value)),
                    options
                        .retry_at
                        .as_ref()
                        .and_then(|deadline| deadline(value)),
                ),
                Err(error) => (true, error.retry_at_ms()),
            };
            {
                let mut timing = timing.lock().unwrap();
                let completed_at = clock();
                timing.completed_at = Some(completed_at);
                timing.failures = if failed {
                    timing.failures.saturating_add(1)
                } else {
                    0
                };
                let delay = (300_000_i128 * (1_i128 << timing.failures.min(3))).min(1_800_000);
                timing.next_at = (i128::from(completed_at) + delay)
                    .max(i128::from(retry_at.unwrap_or_default()));
                // Publish the result while the timing lock still orders new callers.
                let _ = send.send(result.map_err(Arc::new));
            }
        });
        future
    }
}
