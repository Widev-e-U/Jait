//! jait-desktop-core — UI-free port of the Jait the legacy shell desktop main logic.
//!
//! Every module mirrors a slice of `legacy desktop host`:
//! - `settings`    → desktop-settings.json store (get/set/delete, deviceId)
//! - `credentials` → safeStorage-style credential map (keyring-backed)
//! - `info`        → device id, open-folder state, platform facts
//! - `search`      → project search (files/content modes)
//! - `fsops`       → desktop:fs-op simple filesystem ops
//! - `gitops`      → desktop:fs-op git/gh compound operations
//! - `term`        → remote interactive PTY sessions
//! - `tools`       → desktop:tool-op remote tool execution
//! - `providers`   → desktop:provider-op codex/claude-code remote sessions
//!
//! The crate never touches Tauri; `apps/desktop/src-tauri` adapts it.

pub mod credentials;
pub mod fsops;
pub mod gitops;
pub mod info;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub mod project_binary;
pub mod providers;
pub mod runner;
pub mod search;
pub mod settings;
pub mod term;
pub mod tools;
pub mod types;

pub use runner::{ProviderEvent, RunnerHandle, RunnerRegistry, RunnerSpec};
pub use types::ToolResult;

/// Windows `CREATE_NO_WINDOW` flag: keeps spawned console children (cmd,
/// powershell, git, …) from flashing a console window in front of the user.
/// Applied through the [`hide_console`] helpers below; a no-op off-Windows.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Extension used by every `std::process::Command` spawn site in the core.
/// On Windows this sets `CREATE_NO_WINDOW`; other platforms do nothing.
///
/// Legacy shell parity note: the legacy desktop shell's `child_process` runs with the same
/// `windowsHide: true` semantics for a windowed (subsystem=windows) host.
pub trait StdCommandConsoleHide {
    fn hide_console(&mut self);
}

#[cfg(windows)]
impl StdCommandConsoleHide for std::process::Command {
    fn hide_console(&mut self) {
        use std::os::windows::process::CommandExt;
        self.creation_flags(CREATE_NO_WINDOW);
    }
}

#[cfg(not(windows))]
impl StdCommandConsoleHide for std::process::Command {
    fn hide_console(&mut self) {}
}

/// Same suppression for `tokio::process::Command` spawn sites (git/gh and
/// shell-tool runners run async under the glue's tokio runtime).
pub trait TokioCommandConsoleHide {
    fn hide_console(&mut self);
}

#[cfg(windows)]
impl TokioCommandConsoleHide for tokio::process::Command {
    fn hide_console(&mut self) {
        // tokio::process::Command mirrors std's CommandExt on Windows.
        use std::os::windows::process::CommandExt;
        self.creation_flags(CREATE_NO_WINDOW);
    }
}

#[cfg(not(windows))]
impl TokioCommandConsoleHide for tokio::process::Command {
    fn hide_console(&mut self) {}
}

/// Events the desktop host emits to the web UI (mirrors `webContents.send`).
/// The JS shim turns these into `window.jaitDesktop` event listeners.
/// Field names use camelCase on purpose — they must match the legacy desktop shell
/// `webContents.send` payload keys exactly (wire-format parity).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type")]
#[allow(non_snake_case)]
pub enum DesktopEvent {
    /// Replaces `sendProviderEvent` → arrives on renderer channel `gateway:event`.
    #[serde(rename = "provider.event-from-child")]
    ProviderEvent {
        sessionId: String,
        notification: serde_json::Value,
    },
    /// Replaces `sendTerminalOutputEvent` → arrives on renderer channel `gateway:event`.
    #[serde(rename = "terminal.output-from-child")]
    TerminalOutput { terminalId: String, data: String },
    /// Replaces `sendTerminalExitEvent` → arrives on renderer channel `gateway:event`.
    #[serde(rename = "terminal.exit-from-child")]
    TerminalExit {
        terminalId: String,
        exitCode: Option<i32>,
        signal: Option<String>,
    },
    /// Replaces `sendBackgroundCommandCompleteEvent` → arrives on `gateway:event`.
    #[serde(rename = "tool.background-complete-from-child")]
    BackgroundComplete {
        backgroundId: String,
        exitCode: Option<i32>,
        output: String,
    },
    /// Replaces direct channels (`desktop:open-folder`, `window:maximized-change`, …).
    #[serde(rename = "desktop.event")]
    Direct {
        channel: String,
        payload: serde_json::Value,
    },
}

impl DesktopEvent {
    /// Bridge a runner event onto the `gateway:event` wire channel. The
    /// renderer sees the exact same shape the legacy desktop shell `sendProviderEvent`
    /// produced: `{ type, sessionId, ...fields }` (camelCase keys).
    pub fn from_provider_event(event: ProviderEvent) -> DesktopEvent {
        let json = match serde_json::to_value(&event) {
            Ok(json) => json,
            Err(_) => {
                return DesktopEvent::Direct {
                    channel: "gateway:event".into(),
                    payload: serde_json::Value::Null,
                };
            }
        };
        let session_id = json
            .get("sessionId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        DesktopEvent::ProviderEvent {
            sessionId: session_id,
            notification: json,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_event_envelope_preserves_the_session_id() {
        let event = DesktopEvent::from_provider_event(ProviderEvent::Line {
            session_id: "session-1".into(),
            line: "hello".into(),
        });
        let json = serde_json::to_value(event).expect("desktop event serializes");

        assert_eq!(json["type"], "provider.event-from-child");
        assert_eq!(json["sessionId"], "session-1");
        assert_eq!(json["notification"]["sessionId"], "session-1");
        assert!(json["notification"].get("session_id").is_none());
    }
}
