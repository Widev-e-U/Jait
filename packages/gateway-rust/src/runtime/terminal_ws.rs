//! Composed WebSocket terminal controls.
//!
//! The composed runtime mounts four pieces through `Application::mount_websocket`: an
//! authority that scopes terminals to their registry owner, a supervisor for socket input
//! and resize, an output pump that sends each chunk once to the owner's subscribed clients,
//! and a subscribe-time replay of buffered output ordered with that pump. None of them is
//! an embedder hook.

use crate::routes::terminals::{TerminalHandle, TerminalRoutes};
use crate::ws::{TerminalReplayRange, WsAuthorizer, WsHub, WsTerminalControl, WsTerminalReplay};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Output is polled, not pushed: the PTY reader thread only appends bytes, so the pump
/// observes them at a bounded cadence without coupling to the reader.
const OUTPUT_POLL: Duration = Duration::from_millis(25);

/// Terminal writes that may be in flight at once across the gateway. A write can park its
/// blocking thread until the child drains its input, so the bound protects the pool.
const MAX_INFLIGHT_WRITES: usize = 32;

/// Session delivery keeps its pre-mount behaviour: ownership is checked when a client
/// subscribes (the session authority's `session_owned`), not per delivery. Resources have
/// no trusted ACL yet and stay closed. Terminals resolve against the trusted registry.
pub(crate) struct ComposedWsAuthorizer {
    terminals: TerminalRoutes,
}

impl ComposedWsAuthorizer {
    pub(crate) fn new(terminals: TerminalRoutes) -> Self {
        Self { terminals }
    }
}

impl WsAuthorizer for ComposedWsAuthorizer {
    fn can_access_session(&self, _user_id: &str, _session_id: &str) -> Result<bool, String> {
        Ok(true)
    }

    fn can_access_resource(&self, _user_id: &str, _resource_key: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn can_access_terminal(&self, user_id: &str, terminal_id: &str) -> Result<bool, String> {
        Ok(self.terminals.owns_terminal(user_id, terminal_id))
    }
}

/// Terminal input and resize from the socket. Ownership is checked before a write is
/// admitted, so a refused request never occupies a slot. Resize is a non-blocking ioctl.
pub(crate) struct SupervisedTerminalControl {
    terminals: TerminalRoutes,
    writes: WriteAdmission,
}

impl SupervisedTerminalControl {
    pub(crate) fn new(terminals: TerminalRoutes) -> Self {
        Self {
            terminals,
            writes: WriteAdmission::default(),
        }
    }
}

impl WsTerminalControl for SupervisedTerminalControl {
    fn write(&self, user_id: &str, terminal_id: &str, data: &str) -> Result<(), String> {
        if !self.terminals.owns_terminal(user_id, terminal_id) {
            return Err("terminal not found".into());
        }
        let _slot = self.writes.admit(terminal_id)?;
        self.terminals.write(user_id, terminal_id, data)
    }

    fn resize(&self, user_id: &str, terminal_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.terminals.resize(user_id, terminal_id, cols, rows)
    }
}

/// Admits blocking terminal writes: one at a time per terminal, and a gateway-wide cap.
#[derive(Default)]
struct WriteAdmission {
    inflight: Mutex<HashSet<String>>,
}

/// Held for the duration of one blocking write; releasing it frees the terminal and the
/// gateway-wide slot.
struct WriteSlot<'a> {
    admission: &'a WriteAdmission,
    terminal_id: String,
}

impl WriteAdmission {
    fn admit(&self, terminal_id: &str) -> Result<WriteSlot<'_>, String> {
        let mut inflight = self
            .inflight
            .lock()
            .map_err(|_| "terminal input state is poisoned".to_owned())?;
        if inflight.contains(terminal_id) {
            return Err("terminal input is busy".into());
        }
        if inflight.len() >= MAX_INFLIGHT_WRITES {
            return Err("terminal input is saturated".into());
        }
        inflight.insert(terminal_id.to_owned());
        Ok(WriteSlot {
            admission: self,
            terminal_id: terminal_id.to_owned(),
        })
    }
}

impl Drop for WriteSlot<'_> {
    fn drop(&mut self) {
        if let Ok(mut inflight) = self.admission.inflight.lock() {
            inflight.remove(&self.terminal_id);
        }
    }
}

/// Unbounded subscribes replay at most this much of the newest output.
const REPLAY_TAIL_BYTES: usize = 64 * 1024;
/// A bounded (command slice) replay keeps at most this much, from its end.
const REPLAY_MAX_BYTES: usize = 1024 * 1024;
/// How far back a slice may reach to reconnect the partial line it starts in.
const LINE_LOOKBACK_BYTES: usize = 4 * 1024;
/// Polls a closed stream may wait for the shell's exit status before reporting none. PTY
/// EOF can arrive before the process is reapable.
const EXIT_STATUS_GRACE_POLLS: u32 = 40;
/// Shell-integration "command finished" marker; a command slice ends before the last one.
const COMMAND_DONE_MARKER: &[u8] = b"\x1b]633;D";

/// Per-terminal stream cursors shared by the output pump and subscribe-time replay.
///
/// Both take the same lock, so a replay covers exactly the output already sent as live
/// chunks, and every chunk a new subscriber receives afterwards carries a higher sequence
/// number and continues where the replay ended. Cursors are byte offsets into the
/// terminal's stream.
#[derive(Clone)]
pub(crate) struct TerminalStreams {
    terminals: TerminalRoutes,
    streams: Arc<Mutex<HashMap<String, Stream>>>,
}

impl TerminalStreams {
    pub(crate) fn new(terminals: TerminalRoutes) -> Self {
        Self {
            terminals,
            streams: Arc::default(),
        }
    }

    fn handle(&self, terminal_id: &str) -> Option<Arc<dyn TerminalHandle>> {
        self.terminals
            .terminal_handles()
            .into_iter()
            .find_map(|(id, handle)| (id == terminal_id).then_some(handle))
    }
}

impl WsTerminalReplay for TerminalStreams {
    fn subscribe(
        &self,
        hub: &WsHub,
        client_id: &str,
        terminal_id: &str,
        range: TerminalReplayRange,
        acknowledgement: serde_json::Value,
    ) -> bool {
        let handle = self.handle(terminal_id);
        let Ok(mut streams) = self.streams.lock() else {
            return false;
        };
        // Send pending output to existing subscribers first, so the replay below can end
        // at the live edge without overlapping a chunk still to come.
        if let Some(handle) = &handle {
            let stream = streams.entry(terminal_id.to_owned()).or_default();
            advance(hub, terminal_id, handle.as_ref(), stream);
        }
        // The hub consults the terminal authority; a refused client gets no replay.
        if !hub.subscribe_terminal_with_ack(client_id, terminal_id, acknowledgement) {
            return false;
        }
        let (Some(handle), Some(stream)) = (handle, streams.get(terminal_id)) else {
            return true;
        };
        handle.touch();
        let data = replay_text(handle.as_ref(), stream.sent(), range);
        if !data.is_empty() {
            let mut payload = json!({
                "type": "terminal.output",
                "terminalId": terminal_id,
                "data": data,
                "streamId": stream_id(terminal_id),
                "seq": stream.seq,
                "replay": true,
            });
            if let Some(end) = range.end {
                payload["outputOffset"] = json!(end);
            }
            hub.send_to_terminal_subscriber(client_id, terminal_id, "surface.connected", payload);
        }
        if stream.exited {
            hub.send_to_terminal_subscriber(
                client_id,
                terminal_id,
                "surface.connected",
                json!({ "type": "terminal.exit", "terminalId": terminal_id }),
            );
        }
        true
    }
}

fn stream_id(terminal_id: &str) -> String {
    format!("terminal:{terminal_id}")
}

/// Starts the output pump. It holds the hub weakly and ends once the hub is gone.
///
/// Each terminal keeps a byte cursor, so a chunk is sent once; a new subscriber gets the
/// buffered history from [`TerminalStreams::subscribe`].
pub(crate) fn spawn_output_pump(streams: TerminalStreams, hub: &Arc<WsHub>) {
    let weak_hub = Arc::downgrade(hub);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(OUTPUT_POLL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(hub) = weak_hub.upgrade() else {
                return;
            };
            let handles = streams.terminals.terminal_handles();
            let Ok(mut state) = streams.streams.lock() else {
                return;
            };
            state.retain(|id, _| handles.iter().any(|(live, _)| live == id));
            for (id, handle) in handles {
                let stream = state.entry(id.clone()).or_default();
                advance(&hub, &id, handle.as_ref(), stream);
            }
        }
    });
}

/// Sends a terminal's new output, then its exit once the stream has closed.
fn advance(hub: &WsHub, id: &str, handle: &dyn TerminalHandle, stream: &mut Stream) {
    if stream.exited {
        return;
    }
    let output = handle.output_since(stream.offset);
    let first = output.next.saturating_sub(output.bytes.len());
    let mut text = if first > stream.offset {
        // The retained tail is disjoint from any partial character left by the last read.
        stream.utf8.finish()
    } else {
        String::new()
    };
    stream.offset = output.next;
    text.push_str(&stream.utf8.push(&output.bytes));
    if output.closed {
        text.push_str(&stream.utf8.finish());
    }
    if !text.is_empty() {
        stream.seq += 1;
        hub.broadcast_to_terminal(
            id,
            "surface.connected",
            json!({
                "type": "terminal.output",
                "terminalId": id,
                "data": text,
                "streamId": stream_id(id),
                "seq": stream.seq,
                "outputOffset": stream.sent(),
            }),
        );
    }
    if !output.closed {
        return;
    }
    if output.exit_code.is_none() && stream.exit_polls < EXIT_STATUS_GRACE_POLLS {
        stream.exit_polls += 1;
        return;
    }
    stream.exited = true;
    hub.broadcast_to_terminal(
        id,
        "surface.connected",
        json!({
            "type": "terminal.exit",
            "terminalId": id,
            "exitCode": output.exit_code,
            "signal": null,
        }),
    );
}

/// Buffered output for a subscribe, ending at `sent`, the live edge already delivered.
///
/// An unbounded request returns the newest tail from `range.offset` on; a bounded one is a
/// command slice ending before its last "command finished" marker. A slice that starts at
/// its requested offset is prefixed with the partial line it starts in, as the reference
/// slice does.
fn replay_text(handle: &dyn TerminalHandle, sent: usize, range: TerminalReplayRange) -> String {
    let clamp = |value: u64| usize::try_from(value).unwrap_or(usize::MAX).min(sent);
    let end = range.end.map_or(sent, clamp);
    let offset = range.offset.map_or(0, clamp).min(end);
    let window = if range.end.is_some() {
        REPLAY_MAX_BYTES
    } else {
        REPLAY_TAIL_BYTES
    };
    let start = offset.max(end.saturating_sub(window));
    let reconnect = start == offset && offset > 0;
    let fetch_from = if reconnect {
        start.saturating_sub(LINE_LOOKBACK_BYTES)
    } else {
        start
    };
    let output = handle.output_since(fetch_from);
    let bytes = output.bytes;
    let retained_start = output.next.saturating_sub(bytes.len());
    let available = end.saturating_sub(retained_start).min(bytes.len());
    let head = start.saturating_sub(retained_start).min(available);
    let (before, body) = bytes[..available].split_at(head);
    let mut body = body;
    if start > offset {
        // A cut tail starts after its first line break, never inside a sequence.
        if let Some(index) = body.iter().position(|byte| *byte == b'\n') {
            body = &body[index + 1..];
        }
    }
    if range.end.is_some()
        && let Some(index) = body
            .windows(COMMAND_DONE_MARKER.len())
            .rposition(|window| window == COMMAND_DONE_MARKER)
    {
        body = &body[..index];
    }
    if body.is_empty() {
        return String::new();
    }
    let prefix = if reconnect {
        before
            .iter()
            .rposition(|byte| matches!(byte, b'\n' | b'\r'))
            // With the whole history in view, a line without a break starts the stream.
            .map_or(
                if retained_start == 0 { before } else { &[][..] },
                |index| &before[index + 1..],
            )
    } else {
        &[][..]
    };
    let mut out = Vec::with_capacity(prefix.len() + body.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(body);
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Default)]
struct Stream {
    offset: usize,
    utf8: Utf8Carry,
    /// Sequence number of the last chunk sent; 0 before the first.
    seq: u64,
    exit_polls: u32,
    exited: bool,
}

impl Stream {
    /// Cursor just past the bytes already sent as text; a held partial sequence is not.
    fn sent(&self) -> usize {
        self.offset - self.utf8.pending.len()
    }
}

/// Turns a PTY byte stream into text, holding a trailing partial sequence until the next
/// chunk completes it. Invalid bytes become U+FFFD.
#[derive(Default)]
pub(crate) struct Utf8Carry {
    pending: Vec<u8>,
}

impl Utf8Carry {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(text) => {
                    out.push_str(text);
                    self.pending.clear();
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    out.push_str(&String::from_utf8_lossy(&self.pending[..valid]));
                    match error.error_len() {
                        Some(len) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..valid + len);
                        }
                        None => {
                            self.pending.drain(..valid);
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    /// Flushes whatever is still pending, lossily, when the stream ends.
    pub(crate) fn finish(&mut self) -> String {
        let rest = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_INFLIGHT_WRITES, REPLAY_TAIL_BYTES, Stream, TerminalReplayRange, Utf8Carry,
        WriteAdmission, replay_text,
    };
    use crate::routes::terminals::{
        ControlFuture, TerminalHandle, TerminalOutput, TerminalRun, TerminalRunOutcome,
    };

    struct Recorded(Vec<u8>, usize);

    impl TerminalHandle for Recorded {
        fn write(&self, _data: &str) -> Result<(), String> {
            Ok(())
        }
        fn resize(&self, _cols: u16, _rows: u16) {}
        fn run(&self, _: TerminalRun<'_>) -> ControlFuture<'_, Result<TerminalRunOutcome, String>> {
            Box::pin(async { Err("not runnable".to_owned()) })
        }
        fn output_since(&self, from: usize) -> TerminalOutput {
            TerminalOutput {
                next: self.1 + self.0.len(),
                bytes: self
                    .0
                    .get(from.saturating_sub(self.1)..)
                    .unwrap_or_default()
                    .to_vec(),
                closed: false,
                exit_code: None,
            }
        }
    }

    fn range(offset: Option<u64>, end: Option<u64>) -> TerminalReplayRange {
        TerminalReplayRange { offset, end }
    }

    #[test]
    fn replay_ends_at_the_sent_cursor_and_keeps_the_newest_tail() {
        let handle = Recorded(b"$ banner\r\n$ ls\r\nnot-sent-yet".to_vec(), 0);
        let sent = handle.0.len() - b"not-sent-yet".len();
        assert_eq!(
            replay_text(&handle, sent, range(None, None)),
            "$ banner\r\n$ ls\r\n"
        );

        let mut long = vec![b'x'; REPLAY_TAIL_BYTES];
        long.extend_from_slice(b"\nfirst whole line\nlast");
        let handle = Recorded(long, 0);
        let text = replay_text(&handle, handle.0.len(), range(None, None));
        // The cut tail starts after a line break instead of mid-line.
        assert_eq!(text, "first whole line\nlast");
    }

    #[test]
    fn bounded_replay_is_the_command_slice_with_its_line_prefix() {
        let handle = Recorded(b"old\r\n$ make\r\nbuilt\x1b]633;D\r\n$ ".to_vec(), 0);
        let start = b"old\r\n$ ".len() as u64;
        let end = handle.0.len() as u64;
        // Starts mid-line, so the prompt it started on is reconnected; ends before the
        // command-finished marker and the next prompt.
        assert_eq!(
            replay_text(&handle, handle.0.len(), range(Some(start), Some(end))),
            "$ make\r\nbuilt"
        );
        // An end past the live edge is clamped to what was sent.
        assert_eq!(
            replay_text(&handle, 5, range(Some(0), Some(end))),
            "old\r\n"
        );
        // An empty slice replays nothing, not its line prefix.
        assert_eq!(
            replay_text(&handle, handle.0.len(), range(Some(start), Some(start))),
            ""
        );
    }

    #[test]
    fn replay_uses_absolute_offsets_after_retention_trims_the_stream() {
        let handle = Recorded(b"first\nsecond\nfuture".to_vec(), 50);
        assert_eq!(replay_text(&handle, 63, range(Some(12), Some(30))), "");
        assert_eq!(replay_text(&handle, 63, range(Some(45), Some(55))), "first");
        assert_eq!(
            replay_text(&handle, 63, range(Some(58), Some(62))),
            "second"
        );
        assert_eq!(replay_text(&handle, 60, range(None, None)), "first\nseco");
    }

    #[test]
    fn subscribe_range_follows_the_reference_validation() {
        use serde_json::json;
        let parse = |message: serde_json::Value| TerminalReplayRange::from_message(&message);
        assert_eq!(
            parse(json!({"outputOffset": 3.9, "outputEndOffset": 7})),
            range(Some(3), Some(7))
        );
        assert_eq!(
            parse(json!({"outputOffset": -1, "outputEndOffset": 7})),
            range(None, Some(7))
        );
        assert_eq!(
            parse(json!({"outputOffset": 9, "outputEndOffset": 7})),
            range(Some(9), None)
        );
        assert_eq!(parse(json!({"outputOffset": "4"})), range(None, None));
    }

    #[test]
    fn sent_cursor_excludes_a_held_partial_sequence() {
        let mut stream = Stream {
            offset: 3,
            ..Stream::default()
        };
        assert_eq!(stream.utf8.push(&[b'a', b'b', 0xC3]), "ab");
        assert_eq!(stream.sent(), 2);
    }

    #[test]
    fn utf8_carry_holds_a_split_sequence_until_it_completes() {
        let mut carry = Utf8Carry::default();
        assert_eq!(carry.push(&[0xC3]), "");
        assert_eq!(carry.push(&[0xA9, b'!']), "é!");
        assert_eq!(carry.finish(), "");
    }

    #[test]
    fn utf8_carry_replaces_invalid_bytes_and_flushes_a_dangling_tail() {
        let mut carry = Utf8Carry::default();
        assert_eq!(carry.push(b"a\xFFb"), "a\u{FFFD}b");
        assert_eq!(carry.push(&[0xE2, 0x82]), "");
        assert_eq!(carry.finish(), "\u{FFFD}");
    }

    #[test]
    fn write_admission_is_one_per_terminal_and_bounded_across_terminals() {
        let admission = WriteAdmission::default();
        let first = admission.admit("a").unwrap();
        assert!(admission.admit("a").is_err());
        let mut held = vec![first];
        for index in 1..MAX_INFLIGHT_WRITES {
            held.push(admission.admit(&format!("t{index}")).unwrap());
        }
        assert_eq!(
            admission.admit("overflow").err().as_deref(),
            Some("terminal input is saturated")
        );
        drop(held.pop());
        assert!(admission.admit("overflow").is_ok());
    }
}
