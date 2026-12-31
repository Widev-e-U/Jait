//! Async HTTP and WebSocket bridge connecting `jait-tui` to Jait Gateway.
//!
//! Connects to `/ws?surface=tui`, registers capabilities via `ui.client.register`,
//! streams draft/typing state via `ui.client.state`, forwards `ui.control.request`
//! into the TUI event loop, and uses flow-controlled terminal subscriptions
//! (`flowControl: true`, `terminal.credit`, `automatic` input tagging).

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use url::Url;

/// Initial credit window requested by `jait-tui` for flow-controlled terminal streams (256 KiB).
pub const TERMINAL_CREDIT_WINDOW_BYTES: u32 = 256 * 1024;

/// Inbound events from the Jait gateway into the TUI loop.
#[derive(Clone, Debug)]
pub enum GatewayEvent {
    Connected,
    Disconnected(String),
    UiControlRequest {
        request_id: String,
        command: String,
        params: Value,
    },
    TerminalOutput {
        terminal_id: String,
        data: String,
        resynced: bool,
    },
    TerminalSizeLeader {
        terminal_id: String,
        is_leader: bool,
    },
    ChatNotice(String),
}

/// Outbound commands from the TUI loop to the Jait gateway socket.
#[derive(Clone, Debug)]
pub enum GatewayCommand {
    UpdateUiState {
        active_page: Option<String>,
        focused_pane: Option<String>,
        active_tab: Option<String>,
        has_draft: bool,
        user_typing: bool,
        guide_active: bool,
    },
    ControlResponse {
        request_id: String,
        ok: bool,
        data: Option<Value>,
        error: Option<String>,
    },
    Takeover,
    TerminalSubscribe {
        terminal_id: String,
        observe_only: bool,
    },
    TerminalInput {
        terminal_id: String,
        data: String,
        automatic: bool,
    },
    TerminalResize {
        terminal_id: String,
        cols: u16,
        rows: u16,
    },
    TerminalCredit {
        terminal_id: String,
        bytes: u32,
    },
}

/// Build the authenticated `/ws?surface=tui` WebSocket URL from an HTTP(S) gateway base URL.
pub fn build_ws_url(gateway_url: &str, token: &str) -> Result<String, String> {
    let mut url = Url::parse(gateway_url).map_err(|e| format!("Invalid gateway URL: {e}"))?;
    let ws_scheme = match url.scheme() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => return Err(format!("Unsupported gateway scheme: {other}")),
    };
    url.set_scheme(ws_scheme)
        .map_err(|_| "Could not set WebSocket scheme".to_owned())?;
    url.set_path("/ws");
    url.query_pairs_mut()
        .clear()
        .append_pair("surface", "tui")
        .append_pair("token", token);
    Ok(url.to_string())
}

/// Spawn the background WebSocket session task.
pub fn spawn_gateway_ws(
    gateway_url: String,
    token: String,
    session_id: Option<String>,
) -> Result<(mpsc::UnboundedSender<GatewayCommand>, mpsc::UnboundedReceiver<GatewayEvent>), String> {
    let ws_url = build_ws_url(&gateway_url, &token)?;
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<GatewayCommand>();
    let (evt_tx, evt_rx) = mpsc::unbounded_channel::<GatewayEvent>();

    tokio::spawn(async move {
        let Ok((stream, _)) = connect_async(&ws_url).await else {
            let _ = evt_tx.send(GatewayEvent::Disconnected(
                "Could not connect to Jait gateway WebSocket".into(),
            ));
            return;
        };
        let (mut sink, mut source) = stream.split();
        let register = json!({
            "type": "ui.client.register",
            "payload": {
                "surface": "tui",
                "sessionId": session_id,
                "label": "jait-tui",
                "supportsSnapshot": true,
                "supportsPanes": true,
                "supportsTabs": true,
                "supportsPeek": true,
                "supportsLayouts": true,
            }
        });
        if sink.send(Message::Text(register.to_string().into())).await.is_err() {
            let _ = evt_tx.send(GatewayEvent::Disconnected("Handshake failed".into()));
            return;
        }
        let _ = evt_tx.send(GatewayEvent::Connected);

        let mut own_client_id: Option<String> = None;
        loop {
            tokio::select! {
                Some(cmd) = cmd_rx.recv() => {
                    let wire = match cmd {
                        GatewayCommand::UpdateUiState {
                            active_page,
                            focused_pane,
                            active_tab,
                            has_draft,
                            user_typing,
                            guide_active,
                        } => json!({
                            "type": "ui.client.state",
                            "payload": {
                                "activePage": active_page,
                                "focusedPane": focused_pane,
                                "activeTab": active_tab,
                                "hasDraft": has_draft,
                                "userTyping": user_typing,
                                "guideActive": guide_active,
                            }
                        }),
                        GatewayCommand::ControlResponse { request_id, ok, data, error } => json!({
                            "type": "ui.control.response",
                            "payload": {
                                "requestId": request_id,
                                "ok": ok,
                                "data": data,
                                "error": error,
                            }
                        }),
                        GatewayCommand::Takeover => json!({
                            "type": "ui.control.takeover",
                            "payload": {}
                        }),
                        GatewayCommand::TerminalSubscribe { terminal_id, observe_only } => json!({
                            "type": "terminal.subscribe",
                            "terminalId": terminal_id,
                            "observeOnly": observe_only,
                            "flowControl": true,
                            "creditBytes": TERMINAL_CREDIT_WINDOW_BYTES,
                        }),
                        GatewayCommand::TerminalInput { terminal_id, data, automatic } => json!({
                            "type": "terminal.input",
                            "terminalId": terminal_id,
                            "data": data,
                            "automatic": automatic,
                        }),
                        GatewayCommand::TerminalResize { terminal_id, cols, rows } => json!({
                            "type": "terminal.resize",
                            "terminalId": terminal_id,
                            "cols": cols,
                            "rows": rows,
                        }),
                        GatewayCommand::TerminalCredit { terminal_id, bytes } => json!({
                            "type": "terminal.credit",
                            "terminalId": terminal_id,
                            "bytes": bytes,
                        }),
                    };
                    if sink.send(Message::Text(wire.to_string().into())).await.is_err() {
                        break;
                    }
                }
                incoming = source.next() => {
                    let Some(Ok(msg)) = incoming else { break };
                    if let Message::Text(text) = msg
                        && let Ok(parsed) = serde_json::from_str::<Value>(&text)
                    {
                        let kind = parsed.get("type").and_then(Value::as_str).unwrap_or("");
                        let payload = parsed.get("payload").unwrap_or(&Value::Null);
                        match kind {
                            "ui.client.registered" => {
                                own_client_id = payload.get("clientId").and_then(Value::as_str).map(str::to_owned);
                            }
                            "ui.control.request" => {
                                if let (Some(req_id), Some(command)) = (
                                    payload.get("requestId").and_then(Value::as_str),
                                    payload.get("command").and_then(Value::as_str),
                                ) {
                                    let _ = evt_tx.send(GatewayEvent::UiControlRequest {
                                        request_id: req_id.to_owned(),
                                        command: command.to_owned(),
                                        params: payload.get("params").cloned().unwrap_or(json!({})),
                                    });
                                }
                            }
                            "surface.connected" => {
                                let inner_type = payload.get("type").and_then(Value::as_str).unwrap_or("");
                                if inner_type == "terminal.output"
                                    && let (Some(tid), Some(data)) = (
                                        payload.get("terminalId").and_then(Value::as_str),
                                        payload.get("data").and_then(Value::as_str),
                                    )
                                {
                                    let bytes = data.len() as u32;
                                    let _ = evt_tx.send(GatewayEvent::TerminalOutput {
                                        terminal_id: tid.to_owned(),
                                        data: data.to_owned(),
                                        resynced: payload.get("resynced") == Some(&Value::Bool(true)),
                                    });
                                    if bytes > 0 {
                                        let credit = json!({
                                            "type": "terminal.credit",
                                            "terminalId": tid,
                                            "bytes": bytes,
                                        });
                                        let _ = sink.send(Message::Text(credit.to_string().into())).await;
                                    }
                                } else if inner_type == "terminal.size-leader"
                                    && let Some(tid) = payload.get("terminalId").and_then(Value::as_str)
                                {
                                    let leader = payload.get("leaderClientId").and_then(Value::as_str);
                                    let is_leader = own_client_id.as_deref().is_some() && leader == own_client_id.as_deref();
                                    let _ = evt_tx.send(GatewayEvent::TerminalSizeLeader {
                                        terminal_id: tid.to_owned(),
                                        is_leader,
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        let _ = evt_tx.send(GatewayEvent::Disconnected("Gateway connection closed".into()));
    });

    Ok((cmd_tx, evt_rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_ws_tui_surface_url() {
        let ws = build_ws_url("http://127.0.0.1:8000", "tok123").unwrap();
        assert_eq!(ws, "ws://127.0.0.1:8000/ws?surface=tui&token=tok123");
        let wss = build_ws_url("https://jait.example.com", "tok123").unwrap();
        assert_eq!(wss, "wss://jait.example.com/ws?surface=tui&token=tok123");
    }
}
