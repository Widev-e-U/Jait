//! Capture the same explicitly shared, local preview used for screenshots. Only
//! compressed frames cross into the encoder. It receives no project paths or keys.
use super::{PageAction, RecordedFrame};
use crate::{
    execution::process_runner::ProcessCancellation, runtime::preview_mount::PreviewRuntime,
    security::consent_executor::ToolExecutionContext,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
    time::{Instant, timeout},
};

// Each recording has its own compressed-frame cap. Bound concurrent encoders
// across sessions as well, including the time spent collecting frames.
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
const MIB: usize = 1024 * 1024;
const LOST: &str = "Browser control changed. Recording discarded.";
const ENCODER: &str = "Could not encode the recording. Check that FFmpeg is installed.";
const NONE: &str = "No recording for this chat.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Gif,
    Mp4,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Capture,
    Start,
    Status,
    Stop,
}
#[derive(Debug)]
struct Request {
    action: Action,
    format: Option<Format>,
}

impl Request {
    fn parse(value: Value) -> Result<Self, &'static str> {
        // TS `execute` order (`browser-tools.ts:692-705`): status/stop are
        // dispatched before format is ever validated, so a stray format
        // value cannot block stopping a recording. Unknown-field
        // strictness (the Rust schema layer's `additionalProperties:
        // false`) is kept for every action.
        let action = match value.get("action").and_then(Value::as_str) {
            Some("capture") => Action::Capture,
            Some("start") => Action::Start,
            Some("status") => Action::Status,
            Some("stop") => Action::Stop,
            _ => return Err("Action must be capture, start, stop, or status."),
        };
        let unknown = value
            .as_object()
            .is_none_or(|obj| obj.keys().any(|key| key != "action" && key != "format"));
        if unknown {
            return Err("Use capture, start, stop or status with a valid recording format.");
        }
        if matches!(action, Action::Status | Action::Stop) {
            return Ok(Self {
                action,
                format: None,
            });
        }
        let format = match value.get("format") {
            None => None,
            Some(Value::String(text)) if text == "gif" => Some(Format::Gif),
            Some(Value::String(text)) if text == "mp4" => Some(Format::Mp4),
            Some(_) => return Err("Format must be gif or mp4."),
        };
        if action == Action::Capture && format == Some(Format::Mp4) {
            return Err("Capture produces a GIF. Use start for MP4.");
        }
        Ok(Self { action, format })
    }
}

/// One entry per authenticated chat. No context or frame data lives in the
/// registry after encoding. Finished results expire on the next access.
struct Entry {
    root: PathBuf,
    stop: ProcessCancellation,
    result: watch::Sender<Option<Value>>,
    created: Instant,
}

type Key = (String, String);
#[derive(Clone, Default)]
pub(super) struct Recordings(Arc<Mutex<HashMap<Key, Arc<Entry>>>>);
fn failure(reason: &str) -> Value {
    json!({"ok":false,"message":reason})
}

fn record_precheck(ctx: &ToolExecutionContext) -> Option<Value> {
    if ctx.session_id.is_empty() || ctx.project_root.as_os_str().is_empty() {
        return Some(failure("A chat session and project are required."));
    }
    if ctx.cancellation.is_cancelled() {
        return Some(failure("Cancelled"));
    }
    None
}

/// TS start acknowledgement (`browser-tools.ts:800`): GIF starts are
/// announced as "Browser GIF started", MP4 starts as "Browser recording
/// started", both with the auto-end duration in whole seconds.
fn started_message(format: Format, seconds: u64) -> String {
    format!(
        "Browser {} started. Use browser.record stop to save it. Capture ends after {seconds} seconds.",
        match format {
            Format::Gif => "GIF",
            Format::Mp4 => "recording",
        }
    )
}

impl Recordings {
    pub(super) async fn execute(
        &self,
        runtime: Arc<PreviewRuntime>,
        input: Value,
        ctx: &ToolExecutionContext,
        caller: &ToolExecutionContext,
        authority: Option<crate::security::consent_executor::EffectAuthority>,
    ) -> Value {
        // TS execute() guards, in order, before any action handling
        // (`browser-tools.ts:675-676`): a chat session and project are
        // required, and an already-aborted caller is cancelled outright
        // (even `status` must not answer on a cancelled context).
        if let Some(rejection) = record_precheck(ctx) {
            return rejection;
        }
        let request = match Request::parse(input) {
            Ok(r) => r,
            Err(message) => return failure(message),
        };
        let key = (ctx.user_id.clone(), ctx.session_id.clone());
        let entry = {
            let Ok(mut active) = self.0.lock() else {
                return failure("Recordings are unavailable.");
            };
            active.retain(|_, r| {
                r.result.borrow().is_none() || r.created.elapsed() < Duration::from_secs(600)
            });
            let current = active.get(&key);
            if current.is_some_and(|r| r.root != ctx.project_root) {
                return failure("Recording belongs to another project.");
            }
            match request.action {
                Action::Status => {
                    let message = match current {
                        None => NONE,
                        Some(r) if r.stop.is_cancelled() || r.result.borrow().is_some() => {
                            "Recording is finishing or ready."
                        }
                        Some(_) => "Recording is active.",
                    };
                    return json!({"ok":true,"message":message});
                }
                Action::Stop => {
                    let Some(current) = current else {
                        return failure(NONE);
                    };
                    current.stop.cancel();
                    current.clone()
                }
                Action::Capture | Action::Start => {
                    if current.is_some() {
                        return failure("Stop the existing recording first.");
                    }
                    let entry = Arc::new(Entry {
                        root: ctx.project_root.clone(),
                        stop: ProcessCancellation::default(),
                        result: watch::channel(None).0,
                        created: Instant::now(),
                    });
                    active.insert(key.clone(), entry.clone());
                    entry
                }
            }
        };
        if request.action != Action::Stop {
            let capture = request.action == Action::Capture;
            let format = request
                .format
                .unwrap_or(if capture { Format::Gif } else { Format::Mp4 });
            let seconds = if capture {
                3
            } else if format == Format::Gif {
                20
            } else {
                60
            };
            let (ready, started) = tokio::sync::oneshot::channel();
            let startup = ctx.clone();
            let ctx = if capture { ctx } else { caller }.clone();
            let recording = entry.clone();
            tokio::spawn(async move {
                let mut ready = Some(ready);
                let task = async {
                    let _permit = SLOTS
                        .try_acquire()
                        .map_err(|_| "The browser recording limit has been reached.")?;
                    if resolve_ffmpeg().is_none() {
                        return Err(ENCODER);
                    }
                    let first = tokio::select! {biased;
                        ()=startup.cancellation.wait_cancelled()=>return Err("Cancelled"),
                        frame=frame(&runtime,&startup,false)=>frame.ok_or(LOST)?,
                    };
                    if startup.cancellation.is_cancelled() {
                        return Err("Cancelled");
                    }
                    if let Some(signal) = ready.take() {
                        signal.send(()).map_err(|_| "Cancelled")?;
                    }
                    // A successful start outlives the short-lived registry and
                    // its effect token. Keep the original caller cancellation and
                    // the very same project authority watcher for its remaining life.
                    let run = record(&runtime, &ctx, &recording, first, format, seconds);
                    if !capture && let Some(authority) = authority.as_ref() {
                        tokio::select! { biased;
                            _=crate::security::consent_executor::watch_project_authority(authority,&ctx)=>Err(LOST),
                            result=run=>result,
                        }
                    } else {
                        run.await
                    }
                };
                let outcome = tokio::select! {
                    ()=ctx.cancellation.wait_cancelled()=>failure("Cancelled"),
                    answer=timeout(Duration::from_secs(seconds+120),task)=>match answer {
                        Ok(Ok(value))=>value,
                        Ok(Err(message))=>failure(message),
                        Err(_)=>failure("Recording timed out."),
                    }
                };
                recording.result.send_replace(Some(outcome));
            });
            if started.await.is_ok() && !capture {
                return json!({"ok":true,"message":started_message(format, seconds)});
            }
        }
        let mut receiver = entry.result.subscribe();
        let result = tokio::select! {
            ()=ctx.cancellation.wait_cancelled()=>{return failure("Cancelled")},
            response=receiver.wait_for(Option::is_some)=>response.ok().and_then(|v|v.clone()).unwrap_or_else(||failure("Recording was interrupted.")),
        };
        if let Ok(mut active) = self.0.lock()
            && active.get(&key).is_some_and(|r| Arc::ptr_eq(r, &entry))
        {
            active.remove(&key);
        }
        result
    }
}

pub(super) async fn frame(
    runtime: &PreviewRuntime,
    ctx: &ToolExecutionContext,
    full_page: bool,
) -> Option<RecordedFrame> {
    let target = OnceLock::new();
    runtime
        .agent_page(
            &ctx.user_id,
            &ctx.session_id,
            &json!({}),
            PageAction::RecordFrame(ctx, &target, full_page),
        )
        .await?;
    target.into_inner()
}

#[derive(Default)]
struct Frames {
    data: Vec<Vec<u8>>,
    total: usize,
    size: Option<(u32, u32)>,
}
impl Frames {
    fn add(&mut self, bytes: Vec<u8>) -> Result<(), &'static str> {
        if bytes.len() > 8 * MIB || self.total + bytes.len() > 100 * MIB {
            return Err("Recording exceeded its frame storage limit.");
        }
        let size =
            image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
                .into_dimensions()
                .map_err(|_| "Invalid recording frame.")?;
        if size.0 == 0
            || size.1 == 0
            || size.0 > 8192
            || size.1 > 8192
            || size.0 * size.1 > 8_388_608
            || self.size.is_some_and(|initial| initial != size)
        {
            return Err("Browser frame size changed or exceeds the recording limit.");
        }
        self.size = Some(size);
        self.total += bytes.len();
        self.data.push(bytes);
        Ok(())
    }
}

async fn record(
    runtime: &PreviewRuntime,
    ctx: &ToolExecutionContext,
    entry: &Entry,
    mut first: RecordedFrame,
    format: Format,
    seconds: u64,
) -> Result<Value, &'static str> {
    let fps = if format == Format::Gif { 15 } else { 5 };
    let delay = Duration::from_secs_f64(1.0 / f64::from(fps));
    let started = Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let capture = async {
        let mut frames = Frames::default();
        frames.add(std::mem::take(&mut first.screenshot.bytes))?;
        let mut next = started + delay;
        while next < deadline {
            tokio::select! {biased;
                ()=entry.stop.wait_cancelled()=>break,
                ()=tokio::time::sleep_until(next)=>{},
            }
            if !first.origin.is_current() {
                return Err(LOST);
            }
            // Fixed-grid pacing like TS `sleep(max(0, frameInterval -
            // (now - started)))`: the next frame is due one interval
            // after the previous frame's scheduled time, not after its
            // capture completes, so cadence does not drift by capture cost.
            next += delay;
            let current = frame(runtime, ctx, false).await.ok_or(LOST)?;
            if !first
                .screenshot
                .root
                .matches(&current.screenshot.root)
                .unwrap_or(false)
            {
                return Err(LOST);
            }
            frames.add(current.screenshot.bytes)?;
        }
        entry.stop.cancel();
        let count = frames.data.len();
        let rate = (count as f64 / started.elapsed().as_secs_f64()).clamp(1.0, f64::from(fps));
        let output = encode(frames, format, rate).await?;
        // Re-run the DB, origin, viewer, workspace and sharing checks after
        // encoding. Unshare followed by re-share invalidates the first grant.
        let final_frame = frame(runtime, ctx, false).await.ok_or(LOST)?;
        if !first
            .screenshot
            .root
            .matches(&final_frame.screenshot.root)
            .unwrap_or(false)
            || first.revoked.is_cancelled()
            || !first.origin.is_current()
        {
            return Err(LOST);
        }
        // The first frame belongs to the short-lived start request. Publish
        // through the freshly pinned workspace and live recording token, while
        // retaining the original grant and origin checks until the file write.
        Ok::<_, &'static str>((output, count, final_frame.screenshot))
    };
    let (bytes, count, mut screenshot) = tokio::select! {biased;
        ()=first.revoked.wait_cancelled()=>return Err(LOST),
        ()=first.closed.wait_cancelled()=>return Err(LOST),
        result=capture=>result?,
    };
    let ext = if format == Format::Gif { "gif" } else { "mp4" };
    screenshot.relative = PathBuf::from(format!(
        ".jait/artifacts/browser-{}.{ext}",
        uuid::Uuid::new_v4()
    ));
    screenshot.bytes = bytes;
    let saved = screenshot
        .save(first.browser_id, first.origin, first.revoked, first.closed)
        .await
        .ok_or(LOST)?;
    let path = &saved["result"]["path"];
    if format == Format::Gif {
        Ok(
            json!({"ok":true,"message":"Browser GIF ready to play in chat.","data":{"path":path,"frames":count,"format":"gif"}}),
        )
    } else {
        Ok(
            json!({"ok":true,"message":format!("Recording saved to {}", path.as_str().unwrap_or_default()),"data":{"path":path,"frames":count}}),
        )
    }
}

/// Drain an encoder's stdout to EOF while retaining at most `limit + 1`
/// bytes (enough to detect an over-limit result afterwards). Bytes past
/// the cap are discarded as they arrive: stopping the read at the cap
/// would leave the encoder blocked on a full stdout pipe while the feed
/// side blocks on stdin — a deadlock until the outer recording timeout.
/// TS encodes fully and only then size-checks the GIF (`> 10 MiB`).
async fn drain_capped<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        if bytes.len() <= limit {
            let room = limit + 1 - bytes.len();
            bytes.extend_from_slice(&chunk[..read.min(room)]);
        }
    }
    Ok(bytes)
}

/// Locate ffmpeg the way TS `runEncoder("ffmpeg", …)` does — via the
/// parent process `PATH` (`execFile` lookup) — instead of assuming
/// `/usr/bin/ffmpeg`. Only absolute PATH entries are searched (an empty
/// or relative entry would mean the child's cwd); the encoder itself
/// still runs with a cleared environment.
fn resolve_ffmpeg() -> Option<PathBuf> {
    resolve_ffmpeg_in(std::env::var_os("PATH").as_deref())
}

fn resolve_ffmpeg_in(path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("ffmpeg"))
        .find(|candidate| candidate.is_file())
}
async fn encode(frames: Frames, format: Format, rate: f64) -> Result<Vec<u8>, &'static str> {
    use std::io;
    let mut command = Command::new(resolve_ffmpeg().ok_or(ENCODER)?);
    command
        .env_clear()
        .current_dir("/")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-filter_threads",
            "1",
            "-protocol_whitelist",
            "pipe",
            "-f",
            "image2pipe",
            "-framerate",
            &format!("{rate:.3}"),
            "-threads",
            "1",
            "-c:v",
            "png",
            "-i",
            "pipe:0",
            "-an",
            "-threads",
            "2",
        ]);
    let limit = match format {
        Format::Gif => {
            // Generate a palette per frame. A global diff palette can omit a
            // final colour change and buffers the whole clip as raw frames.
            command.args(["-vf","scale=800:600:force_original_aspect_ratio=decrease,split[frames][colors];[colors]palettegen=stats_mode=single[palette];[frames][palette]paletteuse=new=1","-loop","0","-f","gif"]);
            10 * MIB
        }
        Format::Mp4 => {
            command.args(["-vf","scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2","-c:v","libx264","-pix_fmt","yuv420p","-movflags","frag_keyframe+empty_moov+default_base_moof","-f","mp4"]);
            50 * MIB
        }
    };
    let mut child = command.arg("pipe:1").spawn().map_err(|_| ENCODER)?;
    let mut input = child.stdin.take().ok_or(ENCODER)?;
    let output = child.stdout.take().ok_or(ENCODER)?;
    let feed = async move {
        for frame in frames.data {
            input.write_all(&frame).await?;
        }
        input.shutdown().await
    };
    let drain = drain_capped(output, limit);
    let ((), bytes, status) = tokio::try_join!(feed, drain, child.wait()).map_err(|_| ENCODER)?;
    if bytes.len() > limit {
        return Err("Recording is too large. Capture a shorter clip.");
    }
    if !status.success() || bytes.is_empty() {
        return Err(ENCODER);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{AnimationDecoder, ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    fn png(width: u32, color: [u8; 3]) -> Vec<u8> {
        let mut output = Cursor::new(Vec::new());
        RgbImage::from_pixel(width, 50, Rgb(color))
            .write_to(&mut output, ImageFormat::Png)
            .unwrap();
        output.into_inner()
    }

    #[test]
    fn accepts_only_fixed_recording_actions_and_formats() {
        for valid in [
            json!({"action":"capture"}),
            json!({"action":"start","format":"mp4"}),
            json!({"action":"start","format":"gif"}),
            json!({"action":"stop"}),
            json!({"action":"status"}),
            // TS dispatches status/stop before format validation, so a
            // stray format value must not block stopping a recording.
            json!({"action":"stop","format":"bogus"}),
            json!({"action":"status","format":null}),
        ] {
            assert!(Request::parse(valid).is_ok())
        }
        assert_eq!(
            Request::parse(json!({"action":"start","format":"png"})).unwrap_err(),
            "Format must be gif or mp4."
        );
        assert_eq!(
            Request::parse(json!({"action":"start","format":null})).unwrap_err(),
            "Format must be gif or mp4."
        );
        assert_eq!(
            Request::parse(json!({})).unwrap_err(),
            "Action must be capture, start, stop, or status."
        );
        for invalid in [
            Value::Null,
            json!({}),
            json!({"action":"stop","path":"other"}),
            json!({"action":"start","format":null}),
            json!({"action":"capture","format":"mp4"}),
            json!({"action":"start","format":"png"}),
            json!({"action":"capture","duration":20}),
            json!({"action":"start","browserId":"other"}),
        ] {
            assert!(Request::parse(invalid).is_err())
        }
    }

    #[test]
    fn started_message_matches_ts_wording_per_format() {
        assert_eq!(
            started_message(Format::Gif, 20),
            "Browser GIF started. Use browser.record stop to save it. Capture ends after 20 seconds."
        );
        assert_eq!(
            started_message(Format::Mp4, 60),
            "Browser recording started. Use browser.record stop to save it. Capture ends after 60 seconds."
        );
    }

    #[test]
    fn record_precheck_mirrors_ts_guards() {
        use crate::security::consent_executor::{ExecutionOrigin, RuntimeMode};
        let ctx = |session_id: &str, project_root: &str, cancelled: bool| {
            let cancellation = ProcessCancellation::default();
            if cancelled {
                cancellation.cancel();
            }
            ToolExecutionContext {
                user_id: "owner".into(),
                session_id: session_id.into(),
                action_id: "call".into(),
                project_root: project_root.into(),
                origin: ExecutionOrigin::Agent,
                runtime_mode: RuntimeMode::Guarded,
                cancellation,
                on_output: None,
                on_nested_event: None,
            }
        };
        // Healthy context passes.
        assert!(record_precheck(&ctx("s1", "/project", false)).is_none());
        // Missing session or project is rejected first (TS order).
        assert_eq!(
            record_precheck(&ctx("", "/project", false))
                .unwrap()["message"],
            "A chat session and project are required."
        );
        assert_eq!(
            record_precheck(&ctx("s1", "", true)).unwrap()["message"],
            "A chat session and project are required."
        );
        // An already-cancelled caller is rejected even for status.
        assert_eq!(
            record_precheck(&ctx("s1", "/project", true)).unwrap()["message"],
            "Cancelled"
        );
    }

    #[test]
    fn ffmpeg_resolves_from_absolute_path_entries_only() {
        let dir = std::env::temp_dir().join(format!(
            "jait-ffmpeg-resolve-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ffmpeg"), b"fake").unwrap();
        let missing = dir.join("missing");
        assert_eq!(resolve_ffmpeg_in(None), None);
        assert_eq!(
            resolve_ffmpeg_in(Some(std::ffi::OsStr::new("relative/bin"))),
            None
        );
        assert_eq!(
            resolve_ffmpeg_in(Some(missing.as_os_str())),
            None
        );
        let joined = std::env::join_paths([&missing, &dir]).unwrap();
        assert_eq!(
            resolve_ffmpeg_in(Some(joined.as_os_str())),
            Some(dir.join("ffmpeg"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn drain_capped_consumes_beyond_cap_without_buffering_it() {
        // A 4-byte pipe buffer forces writer/reader interleaving: the
        // drain must keep consuming past the cap (or this deadlocks,
        // exactly like the encoder stdout/stdin cycle it prevents).
        let (mut writer, reader) = tokio::io::duplex(4);
        let feed = tokio::spawn(async move {
            writer.write_all(&[7u8; 25]).await.unwrap();
            writer.shutdown().await.unwrap();
        });
        let bytes = drain_capped(reader, 10).await.unwrap();
        assert_eq!(bytes.len(), 11);
        assert!(bytes.iter().all(|byte| *byte == 7));
        feed.await.unwrap();

        let (mut writer, reader) = tokio::io::duplex(64);
        writer.write_all(b"abc").await.unwrap();
        writer.shutdown().await.unwrap();
        assert_eq!(drain_capped(reader, 10).await.unwrap(), b"abc");
    }

    #[test]
    fn rejects_invalid_oversize_or_resized_frames_before_encoding() {
        let mut frames = Frames::default();
        assert!(frames.add(vec![0; 8 * MIB + 1]).is_err());
        assert!(frames.add(b"not a PNG".to_vec()).is_err());
        frames.add(png(100, [180, 15, 20])).unwrap();
        assert!(frames.add(png(101, [80, 90, 120])).is_err());
        frames.total = 100 * MIB;
        assert!(frames.add(png(100, [20, 10, 5])).is_err());
        assert_eq!(frames.data.len(), 1);
    }

    #[tokio::test]
    async fn ffmpeg_pipe_produces_animated_gif_and_fragmented_mp4_when_available() {
        if resolve_ffmpeg().is_none() {
            return;
        }
        for format in [Format::Gif, Format::Mp4] {
            let mut frames = Frames::default();
            frames.add(png(100, [255, 0, 0])).unwrap();
            frames.add(png(100, [0, 0, 255])).unwrap();
            let output = timeout(Duration::from_secs(20), encode(frames, format, 5.0))
                .await
                .unwrap()
                .unwrap();
            if format == Format::Gif {
                let images = image::codecs::gif::GifDecoder::new(Cursor::new(output))
                    .unwrap()
                    .into_frames()
                    .collect_frames()
                    .unwrap();
                assert_eq!(images.len(), 2);
                let first = images[0].buffer().get_pixel(0, 0).0;
                let last = images[1].buffer().get_pixel(0, 0).0;
                assert!(first[0] > 240 && first[2] < 15, "first frame {first:?}");
                assert!(last[2] > 240 && last[0] < 15, "last frame {last:?}");
            } else {
                assert_eq!(&output[4..8], b"ftyp");
                assert!(output.windows(4).any(|bytes| bytes == b"mdat"));
            }
        }
    }
}
