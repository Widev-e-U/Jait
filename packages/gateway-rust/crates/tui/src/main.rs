//! `jait-tui` entrypoint: native Rust multi-pane Jait workspace client.

use crossterm::{
    event::{self, Event},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use jait_tui::{
    config::ConfigManager,
    control::handle_control_command,
    gateway::{GatewayCommand, GatewayEvent, spawn_gateway_ws},
    osc::{format_osc7501_status, format_osc7577_clear, format_osc7577_resume},
    render::{draw, export_styled_frame, render_snapshot},
    workspace::{PaneView, WorkspaceEvent, WorkspaceState},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    io::{self, Write},
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

struct CliArgs {
    gateway_url: String,
    token: Option<String>,
    session: Option<String>,
    demo: bool,
    snapshot: bool,
    snapshot_json: bool,
    render_cells: bool,
    width: u16,
    height: u16,
}

fn parse_args() -> CliArgs {
    let mut args = std::env::args().skip(1);
    let mut out = CliArgs {
        gateway_url: std::env::var("JAIT_GATEWAY_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8000".to_owned()),
        token: std::env::var("JAIT_ACCESS_TOKEN").ok(),
        session: None,
        demo: false,
        snapshot: false,
        snapshot_json: false,
        render_cells: false,
        width: 140,
        height: 38,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--gateway-url" => {
                if let Some(v) = args.next() {
                    out.gateway_url = v;
                }
            }
            "--token" => out.token = args.next(),
            "--session" => out.session = args.next(),
            "--demo" => out.demo = true,
            "--snapshot" => out.snapshot = true,
            "--json" => out.snapshot_json = true,
            "--render-cells" => out.render_cells = true,
            "--width" => {
                if let Some(v) = args.next().and_then(|s| s.parse().ok()) {
                    out.width = v;
                }
            }
            "--height" => {
                if let Some(v) = args.next().and_then(|s| s.parse().ok()) {
                    out.height = v;
                }
            }
            "--help" | "-h" => {
                println!(
                    "jait-tui — Native multi-pane Jait workspace TUI\n\n\
                     Usage:\n  jait-tui [--gateway-url URL] [--session ID] [--demo]\n  \
                     jait-tui --snapshot [--demo] [--width N] [--height N] [--json]\n  \
                     jait-tui --render-cells [--demo] [--width N] [--height N]"
                );
                std::process::exit(0);
            }
            _ => {}
        }
    }
    out
}

fn jait_config_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".jait")
}

fn unix_now_sec() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let args = parse_args();
    let mut cfg = ConfigManager::from_dir(&jait_config_dir());
    let mut ws = if args.demo {
        WorkspaceState::demo_workspace()
    } else {
        WorkspaceState::from_layout(&cfg.layout)
    };

    if args.render_cells {
        let frame = export_styled_frame(&ws, args.width, args.height);
        println!(
            "{}",
            serde_json::to_string(&frame).unwrap_or_else(|_| "{}".into())
        );
        return Ok(());
    }

    if args.snapshot {
        let snap = render_snapshot(&ws, args.width, args.height);
        if args.snapshot_json {
            println!(
                "{}",
                serde_json::to_string_pretty(&snap).unwrap_or_else(|_| "{}".into())
            );
        } else {
            for line in snap.lines {
                println!("{line}");
            }
        }
        return Ok(());
    }

    let ws_bridge = if !args.demo
        && let Some(token) = args.token.as_ref().filter(|t| !t.is_empty())
    {
        spawn_gateway_ws(args.gateway_url.clone(), token.clone(), args.session.clone()).ok()
    } else {
        None
    };
    let (cmd_tx, mut evt_rx) = match ws_bridge {
        Some((tx, rx)) => (Some(tx), Some(rx)),
        None => (None, None),
    };

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let _ = stdout.write_all(format_osc7501_status("idle", None).as_bytes());
    if let (Some(token), Some(session)) = (
        std::env::var("OSC7577_TOKEN").ok().filter(|t| !t.is_empty()),
        args.session.as_deref(),
    ) {
        let cwd = std::env::current_dir()
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        if let Some(seq) = format_osc7577_resume(
            std::process::id(),
            unix_now_sec(),
            &["jait-tui", "--session", session],
            cwd.as_deref(),
            &token,
        ) {
            let _ = stdout.write_all(seq.as_bytes());
        }
    }
    let _ = stdout.flush();

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut running = true;
    while running {
        if cfg.reload_if_changed() {
            ws.apply_layout(&cfg.layout);
            ws.status_banner = Some("Reloaded ~/.jait/tui-layout.json / tui-keys.json.".into());
        } else if let Some(err) = &cfg.last_error {
            ws.status_banner = Some(err.clone());
        }

        if let Some(rx) = evt_rx.as_mut() {
            while let Ok(evt) = rx.try_recv() {
                match evt {
                    GatewayEvent::Connected => {
                        ws.connected = true;
                        ws.gateway_label = format!("{} · ws?surface=tui", args.gateway_url);
                    }
                    GatewayEvent::Disconnected(reason) => {
                        ws.connected = false;
                        ws.status_banner = Some(reason);
                    }
                    GatewayEvent::UiControlRequest {
                        request_id,
                        command,
                        params,
                    } => {
                        let outcome = handle_control_command(&mut ws, &mut cfg, &command, &params);
                        if let Some(tx) = &cmd_tx {
                            let _ = tx.send(match outcome {
                                Ok(data) => GatewayCommand::ControlResponse {
                                    request_id,
                                    ok: true,
                                    data: Some(data),
                                    error: None,
                                },
                                Err(error) => GatewayCommand::ControlResponse {
                                    request_id,
                                    ok: false,
                                    data: None,
                                    error: Some(error),
                                },
                            });
                        }
                    }
                    GatewayEvent::TerminalOutput {
                        terminal_id,
                        data,
                        ..
                    } => {
                        for pane in ws.panes.values_mut() {
                            if let PaneView::Terminal(term) = &mut pane.view
                                && term.terminal_id == terminal_id
                            {
                                term.emulator.process(data.as_bytes());
                            }
                        }
                    }
                    GatewayEvent::TerminalSizeLeader {
                        terminal_id,
                        is_leader,
                    } => {
                        for pane in ws.panes.values_mut() {
                            if let PaneView::Terminal(term) = &mut pane.view
                                && term.terminal_id == terminal_id
                            {
                                term.size_leader = is_leader;
                            }
                        }
                    }
                    GatewayEvent::ChatNotice(notice) => ws.status_banner = Some(notice),
                }
            }
        }

        terminal.draw(|frame| draw(frame, &ws))?;

        if event::poll(Duration::from_millis(40))?
            && let Event::Key(key) = event::read()?
        {
            match ws.handle_key(key, &mut cfg) {
                WorkspaceEvent::Quit => running = false,
                WorkspaceEvent::Takeover => {
                    if let Some(tx) = &cmd_tx {
                        let _ = tx.send(GatewayCommand::Takeover);
                    }
                }
                WorkspaceEvent::TerminalInput { terminal_id, data } => {
                    if let Some(tx) = &cmd_tx {
                        let _ = tx.send(GatewayCommand::TerminalInput {
                            terminal_id,
                            data,
                            automatic: false,
                        });
                    }
                }
                _ => {}
            }
            if let Some(tx) = &cmd_tx {
                let _ = tx.send(GatewayCommand::UpdateUiState {
                    active_page: ws
                        .focused_pane_id()
                        .and_then(|id| ws.panes.get(id))
                        .map(|p| p.view.kind_name().to_owned()),
                    focused_pane: ws.focused_pane_id().map(str::to_owned),
                    active_tab: ws.current_tab().map(|t| t.title.clone()),
                    has_draft: ws.has_active_draft(),
                    user_typing: ws.user_typing,
                    guide_active: ws.guide_cue.is_some(),
                });
            }
        }
    }

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    if let Ok(token) = std::env::var("OSC7577_TOKEN")
        && !token.is_empty()
        && let Some(seq) = format_osc7577_clear(std::process::id(), unix_now_sec(), &token)
    {
        let _ = terminal.backend_mut().write_all(seq.as_bytes());
    }
    terminal.show_cursor()?;
    Ok(())
}
