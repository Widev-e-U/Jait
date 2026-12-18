//! An attached remote PTY uses the same byte cursors and command claim as
//! local terminals. A write is meaningful only on the originally paired node.
use super::{DEFAULT_PROMPT_TIMEOUT, RemoteTerminalSurface, Surface, SurfaceState};
use crate::routes::terminals::{
    ControlFuture, TerminalHandle, TerminalOutput, TerminalRun, TerminalRunOutcome, posix_frame,
    split_marker,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;
use std::time::Duration;

const INPUT_DEADLINE: Duration = Duration::from_secs(8);
pub(super) const BUFFER_BYTES: usize = 4 * 1024 * 1024;

impl RemoteTerminalSurface {
    pub(crate) fn accepts_source(&self, client: &str) -> bool {
        matches!(
            self.state(),
            SurfaceState::Starting | SurfaceState::Running | SurfaceState::Stopping
        ) && self.ws.accepts_terminal_source(client)
    }

    pub(crate) async fn write_checked(&self, data: &str) -> Result<(), String> {
        if self.state() != SurfaceState::Running {
            return Err("Remote terminal is not running".into());
        }
        self.ws
            .proxy_terminal_op(
                &self.node_id,
                "input",
                json!({"terminalId":self.id,"data":data}),
                INPUT_DEADLINE,
            )
            .await?;
        self.touch();
        Ok(())
    }

    pub(crate) async fn resize_checked(&self, cols: u16, rows: u16) -> Result<(), String> {
        if self.state() != SurfaceState::Running {
            return Err("Remote terminal is not running".into());
        }
        self.ws
            .proxy_terminal_op(
                &self.node_id,
                "resize",
                json!({"terminalId":self.id,"cols":cols,"rows":rows}),
                INPUT_DEADLINE,
            )
            .await?;
        let mut state = self.state.lock().expect("terminal state");
        state.cols = cols.into();
        state.rows = rows.into();
        Ok(())
    }

    async fn execute(
        &self,
        command: String,
        marker: String,
        timeout_ms: f64,
    ) -> Result<TerminalRunOutcome, String> {
        if self.state() != SurfaceState::Running {
            return Err("Remote terminal is not running".into());
        }
        self.wait_for_prompt(DEFAULT_PROMPT_TIMEOUT).await;
        let shell = self.shell().unwrap_or_default();
        let data = frame(&shell, &command, &marker)?;
        let capture = self.begin_capture(marker)?;
        self.write_checked(&data).await?;
        let deadline = tokio::time::Instant::now()
            + Duration::from_millis(timeout_ms.clamp(1.0, 86_400_000.0) as u64);
        loop {
            let change = self.changed.notified();
            let closed = matches!(self.state(), SurfaceState::Stopped | SurfaceState::Error);
            let expired = tokio::time::Instant::now() >= deadline;
            {
                let mut capture = capture.lock().expect("command capture");
                if capture.code.is_some() || closed || expired {
                    return Ok(capture.outcome(expired && !closed));
                }
            }
            let _ = tokio::time::timeout_at(deadline, change).await;
        }
    }

    fn begin_capture(
        &self,
        marker: String,
    ) -> Result<std::sync::Arc<std::sync::Mutex<CommandCapture>>, String> {
        let mut state = self.state.lock().expect("terminal state");
        if state.command_capture.upgrade().is_some() {
            return Err("Terminal already has an active command".into());
        }
        let capture = std::sync::Arc::new(std::sync::Mutex::new(CommandCapture::new(marker)));
        state.command_capture = std::sync::Arc::downgrade(&capture);
        Ok(capture)
    }
}

impl TerminalHandle for RemoteTerminalSurface {
    fn cancel_run(self: std::sync::Arc<Self>) -> ControlFuture<'static, Result<(), String>> {
        Box::pin(async move { self.stop(Some("command cancelled".into())).await })
    }

    fn write(&self, data: &str) -> Result<(), String> {
        if self.state() != SurfaceState::Running {
            return Err("Remote terminal is not running".into());
        }
        self.ws.send_terminal_op(
            &self.node_id,
            "input",
            json!({"terminalId":self.id,"data":data}),
        )?;
        self.touch();
        Ok(())
    }
    fn resize(&self, cols: u16, rows: u16) {
        RemoteTerminalSurface::resize(self, cols.into(), rows.into());
    }
    fn touch(&self) {
        RemoteTerminalSurface::touch(self);
    }
    fn run(
        &self,
        request: TerminalRun<'_>,
    ) -> ControlFuture<'_, Result<TerminalRunOutcome, String>> {
        Box::pin(self.execute(
            request.command.to_owned(),
            request.marker.to_owned(),
            request.timeout_ms,
        ))
    }
    fn output_since(&self, from: usize) -> TerminalOutput {
        let state = self.state.lock().expect("terminal state");
        let mut remaining = state
            .total_bytes
            .saturating_sub(from)
            .min(state.retained_bytes);
        let mut bytes = vec![0; remaining];
        // Consume from the end so an idle terminal need not scan its history on every tick.
        for chunk in state.output.iter().rev() {
            if remaining == 0 {
                break;
            }
            let n = remaining.min(chunk.len());
            bytes[remaining - n..remaining].copy_from_slice(&chunk.as_bytes()[chunk.len() - n..]);
            remaining -= n;
        }
        TerminalOutput {
            bytes,
            next: state.total_bytes,
            closed: matches!(state.status, SurfaceState::Stopped | SurfaceState::Error),
            exit_code: state.exit_code,
        }
    }
}

/// Observe command output before replay history is trimmed. The command future
/// owns this capture, so dropping the future immediately releases its buffer.
pub(super) struct CommandCapture {
    marker: String,
    line_tail: Vec<u8>,
    bytes: std::collections::VecDeque<u8>,
    code: Option<i64>,
}

impl CommandCapture {
    fn new(marker: String) -> Self {
        Self {
            marker,
            line_tail: Vec::new(),
            bytes: Default::default(),
            code: None,
        }
    }

    pub(super) fn append(&mut self, data: &[u8]) {
        if self.code.is_some() {
            return;
        }
        // A signed i64 needs at most 20 printed bytes, plus a line ending.
        let limit = self.marker.len() + 21;
        let mut used = 0;
        for part in data.split_inclusive(|b| matches!(b, b'\r' | b'\n')) {
            used += part.len();
            let suffix = &part[part.len().saturating_sub(limit)..];
            let discard = self.line_tail.len().saturating_sub(limit - suffix.len());
            self.line_tail.drain(..discard);
            self.line_tail.extend_from_slice(suffix);
            if matches!(part.last(), Some(b'\r' | b'\n')) {
                self.code = complete_marker(&self.line_tail, &self.marker);
                self.line_tail.clear();
                if self.code.is_some() {
                    break;
                }
            }
        }
        let tail = &data[used.saturating_sub(BUFFER_BYTES)..used];
        let discard = self.bytes.len().saturating_sub(BUFFER_BYTES - tail.len());
        self.bytes.drain(..discard);
        self.bytes.extend(tail);
    }

    fn outcome(&mut self, deadline_expired: bool) -> TerminalRunOutcome {
        TerminalRunOutcome {
            raw_output: String::from_utf8_lossy(self.bytes.make_contiguous()).into_owned(),
            exit_code: self.code,
            timed_out: deadline_expired && self.code.is_none(),
        }
    }
}

/// A split status code is not complete until the shell writes its newline.
/// Truncated or spoofed prompt text must never turn into a success.
fn complete_marker(raw: &[u8], marker: &str) -> Option<i64> {
    let needle = marker.as_bytes();
    if needle.is_empty() {
        return None;
    }
    let start = raw.windows(needle.len()).rposition(|w| w == needle)? + needle.len();
    let tail = &raw[start..];
    let end = tail.iter().position(|b| matches!(*b, b'\r' | b'\n'))?;
    std::str::from_utf8(&tail[..end]).ok()?.parse().ok()
}

fn frame(shell: &str, command: &str, marker: &str) -> Result<String, String> {
    if crate::execution::shell_prompt::is_powershell_shell(shell) {
        // Keep a multiline command in one PSReadLine submission. This is
        // evaluated by the connected shell, without a gateway scratch file.
        let (first, last) = split_marker(marker);
        let body = STANDARD.encode(command.as_bytes());
        return Ok(format!(
            "$__jait_m='{first}'+'{last}'; . ([scriptblock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{body}')))); $__jait_s=if ($?) {{0}} elseif ($null -ne $LASTEXITCODE) {{$LASTEXITCODE}} else {{1}}; Write-Output (\"`n\" + $__jait_m + $__jait_s)\r"
        ));
    }
    let file = shell.rsplit(['/', '\\']).next().unwrap_or_default();
    if matches!(
        file.to_ascii_lowercase().as_str(),
        "cmd" | "cmd.exe" | "fish" | "nu" | "nu.exe"
    ) {
        return Err("This shell supports interactive input but not command capture".into());
    }
    Ok(posix_frame(command, marker))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_powershell_submits_the_exact_script_as_one_line() {
        let marker = "__JAIT_EXIT__123_aabbcc__";
        let command = "# tabs and quotes\r\n$val = \"雪’s\"\t# comment\nWrite-Output $val";
        for shell in [
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            "pwsh.exe",
        ] {
            let wire = frame(shell, command, marker).unwrap();
            let line = wire.strip_suffix('\r').expect("one terminal submission");
            assert!(
                line.bytes()
                    .all(|byte| byte.is_ascii_graphic() || byte == b' ')
            );
            assert!(line.contains(". ([scriptblock]::Create([Text.Encoding]::UTF8.GetString("));
            // A successful native command leaves $LASTEXITCODE = 0, which is
            // falsy — the TS null check is required to report exit 0.
            assert!(line.contains("elseif ($null -ne $LASTEXITCODE)"), "{line}");
            let (_, rest) = line.split_once("[Convert]::FromBase64String('").unwrap();
            let (encoded, _) = rest.split_once("'))));").unwrap();
            assert_eq!(
                STANDARD.decode(encoded).unwrap().as_slice(),
                command.as_bytes()
            );
            assert!(!line.contains(marker));
        }
    }

    #[test]
    fn marker_needs_complete_exit_code_and_survives_fragmented_output() {
        let marker = "__JAIT_EXIT__123_aabbcc__";
        for shell in ["/bin/bash", r"C:\Windows\PowerShell.exe", "pwsh"] {
            let wire = frame(shell, "echo 'hi'\necho done", marker).unwrap();
            assert!(!wire.contains(marker));
            if shell != "/bin/bash" {
                assert!(wire.contains("FromBase64String('ZWNobyAnaGknCmVjaG8gZG9uZQ==')"));
                assert!(!wire.contains('\n'));
                assert!(wire.ends_with('\r'));
            }
        }
        assert_eq!(
            complete_marker(format!("{marker}1").as_bytes(), marker),
            None
        );
        assert_eq!(
            complete_marker(format!("{marker}127\r\n").as_bytes(), marker),
            Some(127)
        );
        assert_eq!(
            complete_marker(format!("{marker}-2\n").as_bytes(), marker),
            Some(-2)
        );
        assert_eq!(complete_marker(b"PS C:\\>", marker), None);
    }
}
