//! An attached remote PTY uses the same byte cursors and command claim as
//! local terminals. A write is meaningful only on the originally paired node.
use super::{DEFAULT_PROMPT_TIMEOUT, RemoteTerminalSurface, Surface, SurfaceState};
use crate::routes::terminals::{
    ControlFuture, TerminalHandle, TerminalOutput, TerminalRun, TerminalRunOutcome, posix_frame,
    split_marker,
};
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
        let mut cursor = self.state.lock().expect("terminal state").total_bytes;
        self.write_checked(&data).await?;
        let mut raw = Vec::new();
        let deadline = tokio::time::Instant::now()
            + Duration::from_millis(timeout_ms.clamp(1.0, 86_400_000.0) as u64);
        loop {
            let change = self.changed.notified();
            let output = self.output_since(cursor);
            cursor = output.next;
            let scan = raw.len().saturating_sub(marker.len() + 32);
            raw.extend_from_slice(&output.bytes);
            let code = complete_marker(&raw[scan..], &marker);
            if raw.len() > BUFFER_BYTES {
                raw.drain(..raw.len() - BUFFER_BYTES);
            }
            if code.is_some() || output.closed {
                return Ok(TerminalRunOutcome {
                    raw_output: String::from_utf8_lossy(&raw).into_owned(),
                    exit_code: code,
                    timed_out: false,
                });
            }
            if tokio::time::Instant::now() >= deadline
                || tokio::time::timeout_at(deadline, change).await.is_err()
            {
                return Ok(TerminalRunOutcome {
                    raw_output: String::from_utf8_lossy(&raw).into_owned(),
                    exit_code: None,
                    timed_out: true,
                });
            }
        }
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
        let body = command
            .replace('\'', "''")
            .replace('\r', "'+[char]13+'")
            .replace('\n', "'+[char]10+'");
        return Ok(format!(
            "$__jait_m='{first}'+'{last}'; . ([scriptblock]::Create('{body}')); $__jait_s=if ($?) {{0}} elseif ($LASTEXITCODE) {{$LASTEXITCODE}} else {{1}}; Write-Output (\"`n\" + $__jait_m + $__jait_s)\r"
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
    fn marker_needs_complete_exit_code_and_survives_fragmented_output() {
        let marker = "__JAIT_EXIT__123_aabbcc__";
        for shell in ["/bin/bash", r"C:\Windows\PowerShell.exe", "pwsh"] {
            let wire = frame(shell, "echo 'hi'\necho done", marker).unwrap();
            assert!(!wire.contains(marker));
            if shell != "/bin/bash" {
                assert!(wire.contains("echo ''hi'''+[char]10+'echo done"));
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
