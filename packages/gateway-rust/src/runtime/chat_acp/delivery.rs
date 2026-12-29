//! Per-turn ACP chat delivery. The owner loop polls one write alongside provider
//! events and consent. Pending pages never start sink futures of their own.
use super::{ACP_STREAM_BATCH_EVENTS, ACP_STREAM_BATCH_TEXT_BYTES, AcpDeltaKind};
use crate::providers::acp_provider::{
    ACP_DELIVERY_FULL as FULL, ACP_DELIVERY_IO as IO_ERROR, ACP_DELIVERY_STALLED as STALLED,
};
use crate::providers::openai_stream::{BatchEventSink, EventSink};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, Write},
    time::Duration,
};
use tokio::time::{Instant, timeout};

const PAGE_EVENTS: usize = 256;
const PAGE_BYTES: usize = 256 * 1024;
const MAX_SPILL_BYTES: usize = 16 * 1024 * 1024;
const MAX_SPILL_PAGES: usize = 32;
const WRITE_IDLE: Duration = Duration::from_secs(60);
const SPILL_IO: Duration = Duration::from_secs(2);

type Frames = VecDeque<Value>;

// Anonymous after creation on Unix, exclusively opened with delete-on-close on
// Windows. Never derive paths from the provider, project, session or tool name.
fn private_file() -> io::Result<File> {
    #[cfg(test)]
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("acp-spill-{}", std::process::id()));
    #[cfg(not(test))]
    let root = {
        let home = std::env::home_dir().ok_or_else(|| io::Error::other("missing home"))?;
        crate::state_directory::state_directory(
            &home,
            std::env::var("JAIT_STATE_DIR").ok().as_deref(),
        )
        .map_err(io::Error::other)?
    };
    std::fs::create_dir_all(&root)?;
    let path = root.join(format!(".acp-{}", uuid::Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x04000000;
        options
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    }
    let file = options.open(&path)?;
    #[cfg(not(windows))]
    std::fs::remove_file(path)?;
    Ok(file)
}

async fn disk<T: Send + 'static>(
    operation: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, String> {
    match timeout(SPILL_IO, tokio::task::spawn_blocking(operation)).await {
        Ok(Ok(Ok(value))) => Ok(value),
        _ => Err(IO_ERROR.into()),
    }
}

struct Spill {
    file: File,
    bytes: usize,
}

impl Spill {
    async fn save(data: Vec<u8>) -> Result<Self, String> {
        disk(move || {
            let mut file = private_file()?;
            file.write_all(&data)?;
            Ok(Self {
                file,
                bytes: data.len(),
            })
        })
        .await
    }

    async fn load(mut self) -> Result<Frames, String> {
        disk(move || {
            self.file.rewind()?;
            let mut data = vec![0; self.bytes];
            self.file.read_exact(&mut data)?;
            decode(&data)
        })
        .await
    }
}

// One JSON value per line. Count the actual bytes kept in memory and on disk.
fn decode(data: &[u8]) -> io::Result<Frames> {
    serde_json::Deserializer::from_slice(data)
        .into_iter::<Value>()
        .collect::<Result<Frames, _>>()
        .map_err(io::Error::other)
}

#[derive(Default)]
struct Backlog {
    pages: VecDeque<Spill>,
    disk_bytes: usize,
    tail: Vec<u8>,
    tail_count: usize,
    count: usize,
    peak: usize,
    peak_bytes: usize,
    spilled: usize,
}

impl Backlog {
    async fn push(&mut self, event: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&event).map_err(|_| IO_ERROR.to_owned())?;
        bytes.push(b'\n');
        if self.disk_bytes + self.tail.len() + bytes.len() > MAX_SPILL_BYTES {
            return Err(FULL.into());
        }
        if self.tail_count != 0
            && (self.tail_count == PAGE_EVENTS || self.tail.len() + bytes.len() > PAGE_BYTES)
        {
            self.seal().await?;
        }
        self.tail.extend_from_slice(&bytes);
        self.tail_count += 1;
        self.count += 1;
        self.peak = self.peak.max(self.count);
        self.peak_bytes = self.peak_bytes.max(self.disk_bytes + self.tail.len());
        // A single large update may exceed a regular page.
        if self.tail.len() > PAGE_BYTES {
            self.seal().await?;
        }
        Ok(())
    }

    async fn seal(&mut self) -> Result<(), String> {
        if self.pages.len() == MAX_SPILL_PAGES {
            return Err(FULL.into());
        }
        let page = Spill::save(std::mem::take(&mut self.tail)).await?;
        self.disk_bytes += page.bytes;
        self.spilled += page.bytes;
        self.pages.push_back(page);
        self.tail_count = 0;
        Ok(())
    }

    fn next(&mut self) -> Result<Option<Page>, String> {
        if let Some(page) = self.pages.pop_front() {
            self.disk_bytes -= page.bytes;
            return Ok(Some(Page::Disk(page)));
        }
        if self.tail_count == 0 {
            return Ok(None);
        }
        let frames = decode(&self.tail).map_err(|_| IO_ERROR.to_owned())?;
        self.tail.clear();
        self.tail_count = 0;
        Ok(Some(Page::Ready(frames)))
    }
}

enum Page {
    Ready(Frames),
    Disk(Spill),
}

fn delta(frame: &Value) -> Option<(AcpDeltaKind, &str)> {
    let kind = match frame["type"].as_str()? {
        "token" => AcpDeltaKind::Token,
        "thinking" => AcpDeltaKind::Thinking,
        _ => return None,
    };
    Some((kind, frame["content"].as_str()?))
}

fn take_batch(
    frames: &mut Frames,
    seen: [bool; 2],
    content: &mut String,
    thinking: &mut String,
) -> Vec<Value> {
    let first = frames.pop_front().expect("nonempty ACP page");
    let Some((kind, text)) = delta(&first) else {
        return vec![first];
    };
    let target = match kind {
        AcpDeltaKind::Token => content,
        AcpDeltaKind::Thinking => thinking,
    };
    let first_of_kind = !seen[kind as usize];
    let mut bytes = text.len();
    target.push_str(text);
    let mut batch = vec![first];
    if !first_of_kind {
        while batch.len() < ACP_STREAM_BATCH_EVENTS
            && let Some((next_kind, text)) = frames.front().and_then(delta)
            && kind == next_kind
            && bytes + text.len() <= ACP_STREAM_BATCH_TEXT_BYTES
        {
            target.push_str(text);
            bytes += text.len();
            batch.push(frames.pop_front().unwrap());
        }
    }
    batch
}

struct Written {
    remaining: Frames,
    count: usize,
    content: String,
    thinking: String,
}

pub(super) struct Delivery {
    sink: EventSink,
    batch: BatchEventSink,
    backlog: Backlog,
    active: Option<BoxFuture<'static, Result<Written, String>>>,
    seen: [bool; 2],
    started: Instant,
    slowest: Duration,
    writes: usize,
    committed: usize,
}

impl Delivery {
    pub(super) fn new(sink: EventSink, batch: BatchEventSink) -> Self {
        Self {
            sink,
            batch,
            backlog: Backlog::default(),
            active: None,
            seen: [false, false],
            started: Instant::now(),
            slowest: Duration::ZERO,
            writes: 0,
            committed: 0,
        }
    }

    pub(super) fn submitted(&self) -> usize {
        self.committed + self.backlog.count
    }

    pub(super) async fn push(&mut self, frame: Value) -> Result<(), String> {
        if self.active.is_none() {
            self.backlog.count = 1;
            self.start(Page::Ready(VecDeque::from([frame])));
        } else {
            self.backlog.push(frame).await?;
        }
        Ok(())
    }

    fn start(&mut self, page: Page) {
        let sink = self.sink.clone();
        let batch = self.batch.clone();
        let seen = self.seen;
        self.started = Instant::now();
        let deadline = self.started + WRITE_IDLE;
        self.active = Some(Box::pin(async move {
            let mut remaining = match page {
                Page::Ready(frames) => frames,
                Page::Disk(page) => page.load().await?,
            };
            let mut content = String::new();
            let mut thinking = String::new();
            let mut frames = take_batch(&mut remaining, seen, &mut content, &mut thinking);
            let count = frames.len();
            // The individual sink also handles event-specific context and approval metadata.
            let write = if count == 1 {
                sink(frames.pop().unwrap())
            } else {
                batch(frames)
            };
            tokio::time::timeout_at(deadline, write)
                .await
                .map_err(|_| STALLED.to_owned())??;
            Ok(Written {
                remaining,
                count,
                content,
                thinking,
            })
        }));
    }

    // Cancellation safe in select!: the in-flight write (including a page read)
    // stays in self. Only a completed write consumes its slot and resets the timer.
    pub(super) async fn progress(
        &mut self,
        content: &mut String,
        thinking: &mut String,
    ) -> Result<usize, String> {
        let Some(active) = self.active.as_mut() else {
            return std::future::pending().await;
        };
        let written = active.await?;
        self.active = None;
        self.slowest = self.slowest.max(self.started.elapsed());
        self.writes += 1;
        content.push_str(&written.content);
        thinking.push_str(&written.thinking);
        self.seen = [!content.is_empty(), !thinking.is_empty()];
        self.committed += written.count;
        self.backlog.count -= written.count;
        if !written.remaining.is_empty() {
            self.start(Page::Ready(written.remaining));
        } else if let Some(page) = self.backlog.next()? {
            self.start(page);
        }
        Ok(self.committed)
    }

    pub(super) async fn drain(
        &mut self,
        content: &mut String,
        thinking: &mut String,
    ) -> Result<(), String> {
        while self.active.is_some() {
            self.progress(content, thinking).await?;
        }
        Ok(())
    }
}

impl Drop for Delivery {
    fn drop(&mut self) {
        let mut elapsed = self.slowest;
        if self.active.is_some() {
            elapsed = elapsed.max(self.started.elapsed());
        }
        if elapsed >= Duration::from_millis(250) || self.backlog.spilled > 0 {
            eprintln!(
                "[acp] chat delivery writes={} slowest_ms={} peak_events={} peak_bytes={} spilled_bytes={}",
                self.writes,
                elapsed.as_millis(),
                self.backlog.peak,
                self.backlog.peak_bytes,
                self.backlog.spilled,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn token(i: usize) -> Value {
        json!({"type":"token", "content":format!("{i}🐾")})
    }

    fn sinks(batch: BatchEventSink) -> Delivery {
        let one = batch.clone();
        Delivery::new(Arc::new(move |frame| one(vec![frame])), batch)
    }

    #[tokio::test]
    async fn ready_acp_delta_batch_keeps_first_token_and_control_events_in_order() {
        let saved = Arc::new(Mutex::new(Vec::new()));
        let copy = saved.clone();
        let mut delivery = sinks(Arc::new(move |batch| {
            let copy = copy.clone();
            Box::pin(async move {
                copy.lock().unwrap().push(batch);
                Ok(())
            })
        }));
        let steer = json!({"type":"steering","message":"pivot"});
        let thought = json!({"type":"thinking","content":"next"});
        for frame in [
            token(1),
            token(2),
            token(3),
            steer.clone(),
            token(4),
            thought.clone(),
            thought.clone(),
        ] {
            delivery.push(frame).await.unwrap();
        }
        let mut text = String::new();
        let mut thinking = String::new();
        delivery.drain(&mut text, &mut thinking).await.unwrap();
        assert_eq!(
            *saved.lock().unwrap(),
            vec![
                vec![token(1)],
                vec![token(2), token(3)],
                vec![steer],
                vec![token(4)],
                vec![thought.clone()],
                vec![thought],
            ]
        );
        assert_eq!(text, "1🐾2🐾3🐾4🐾");
        assert_eq!(thinking, "nextnext");
    }

    #[tokio::test]
    async fn acp_spill_round_trips_order_and_releases_budget() {
        let mut backlog = Backlog::default();
        for i in 0..(2 * PAGE_EVENTS + 1) {
            backlog.push(token(i)).await.unwrap();
        }
        assert_eq!(backlog.pages.len(), 2);
        let mut output = Frames::new();
        while let Some(page) = backlog.next().unwrap() {
            output.extend(match page {
                Page::Ready(ready) => ready,
                Page::Disk(page) => page.load().await.unwrap(),
            });
        }
        assert_eq!(backlog.disk_bytes, 0);
        assert_eq!(
            output,
            (0..(2 * PAGE_EVENTS + 1)).map(token).collect::<Frames>()
        );
    }

    #[tokio::test]
    async fn acp_spill_rejects_excess_bytes_and_preserves_committed_prefix() {
        let saved = Arc::new(Mutex::new(Vec::new()));
        let copy = saved.clone();
        let mut delivery = sinks(Arc::new(move |frames| {
            let copy = copy.clone();
            Box::pin(async move {
                copy.lock().unwrap().extend(frames);
                Ok(())
            })
        }));
        let mut text = String::new();
        let mut thinking = String::new();
        delivery.push(token(0)).await.unwrap();
        delivery.push(token(1)).await.unwrap();
        delivery.progress(&mut text, &mut thinking).await.unwrap();
        let chunk = json!({"type":"tool_output","content":"x".repeat(1024 * 1024)});
        for _ in 0..15 {
            delivery.push(chunk.clone()).await.unwrap();
        }
        assert_eq!(delivery.push(chunk).await.unwrap_err(), FULL);
        drop(delivery);
        assert_eq!(*saved.lock().unwrap(), [token(0)]);
        assert_eq!(text, "0🐾");
    }

    #[tokio::test]
    async fn acp_spill_read_failure_is_local_and_never_skips_a_page() {
        let page = Spill::save(b"{\"type\":\"token\",\"content\":\"x\"}\n".to_vec())
            .await
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let info = page.file.metadata().unwrap();
            assert_eq!(info.nlink(), 0);
            assert_eq!(info.mode() & 0o077, 0);
        }
        page.file.set_len(0).unwrap();
        assert_eq!(page.load().await.unwrap_err(), IO_ERROR);
    }

    #[tokio::test(start_paused = true)]
    async fn acp_writer_resets_idle_deadline_on_progress_only() {
        let mut delivery = sinks(Arc::new(|_| {
            Box::pin(async {
                tokio::time::sleep(WRITE_IDLE - Duration::from_secs(1)).await;
                Ok(())
            })
        }));
        let mut text = String::new();
        let mut thinking = String::new();
        for i in 0..3 {
            delivery.push(token(i)).await.unwrap();
        }
        delivery.drain(&mut text, &mut thinking).await.unwrap();
        assert_eq!(text, "0🐾1🐾2🐾");

        let mut blocked = sinks(Arc::new(|_| Box::pin(std::future::pending())));
        blocked.push(token(3)).await.unwrap();
        tokio::time::advance(WRITE_IDLE - Duration::from_secs(1)).await;
        blocked.push(token(4)).await.unwrap();
        let start = Instant::now();
        assert_eq!(
            blocked
                .progress(&mut text, &mut thinking)
                .await
                .unwrap_err(),
            STALLED
        );
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(text, "0🐾1🐾2🐾");
    }
}
