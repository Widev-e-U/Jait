//! `ratatui` UI rendering, deterministic `TestBackend` snapshots (`tui.snapshot`),
//! and full styled cell-grid serialization for visual screenshot verification.

use crate::workspace::{
    Pane, PaneNode, PaneView, PeekOverlay, SplitDirection, Urgency, WorkspaceState,
};
use ratatui::{
    Frame, Terminal,
    backend::TestBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
};
use serde::Serialize;

/// Deterministic snapshot returned by `tui.snapshot` so agents can verify rendered UI.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TuiSnapshot {
    pub width: u16,
    pub height: u16,
    pub active_tab: Option<String>,
    pub focused_pane: Option<String>,
    pub sidebar_visible: bool,
    pub peek_open: bool,
    pub floating_shell_visible: bool,
    pub guide_target: Option<String>,
    pub lines: Vec<String>,
}

/// Styled terminal cell exported for PNG screenshot rendering.
#[derive(Clone, Debug, Serialize)]
pub struct ExportedCell {
    pub ch: String,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub bold: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ExportedFrame {
    pub width: u16,
    pub height: u16,
    pub rows: Vec<Vec<ExportedCell>>,
}

struct Palette {
    accent: Color,
    border: Color,
    text: Color,
    muted: Color,
    blocked: Color,
    error: Color,
    done: Color,
    working: Color,
    guide_bg: Color,
    bg: Color,
}

impl Palette {
    fn for_state(no_color: bool) -> Self {
        if no_color {
            Self {
                accent: Color::Reset,
                border: Color::Reset,
                text: Color::Reset,
                muted: Color::Reset,
                blocked: Color::Reset,
                error: Color::Reset,
                done: Color::Reset,
                working: Color::Reset,
                guide_bg: Color::Reset,
                bg: Color::Reset,
            }
        } else {
            Self {
                accent: Color::Rgb(56, 189, 248),
                border: Color::Rgb(71, 85, 105),
                text: Color::Rgb(241, 245, 249),
                muted: Color::Rgb(148, 163, 184),
                blocked: Color::Rgb(251, 191, 36),
                error: Color::Rgb(248, 113, 113),
                done: Color::Rgb(74, 222, 128),
                working: Color::Rgb(96, 165, 250),
                guide_bg: Color::Rgb(30, 58, 95),
                bg: Color::Rgb(15, 23, 42),
            }
        }
    }

    fn urgency_color(&self, u: Urgency) -> Color {
        match u {
            Urgency::Blocked => self.blocked,
            Urgency::Error => self.error,
            Urgency::Done => self.done,
            Urgency::Working => self.working,
            Urgency::Idle => self.muted,
        }
    }
}

/// Draw the full multi-pane Jait workspace onto any `ratatui::Frame`.
pub fn draw(frame: &mut Frame, ws: &WorkspaceState) {
    let palette = Palette::for_state(ws.no_color);
    let area = frame.area();
    if !ws.no_color {
        frame.render_widget(
            Block::default().style(Style::default().bg(palette.bg).fg(palette.text)),
            area,
        );
    }

    let root_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(area);

    render_tab_bar(frame, root_chunks[0], ws, &palette);

    let body = root_chunks[1];
    let (sidebar_area, workspace_area) = if ws.sidebar_visible && body.width >= 50 {
        let width = ws.sidebar_width.min(body.width / 3).max(20);
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(width), Constraint::Min(24)])
            .split(body);
        (Some(cols[0]), cols[1])
    } else {
        (None, body)
    };

    if let Some(sb_area) = sidebar_area {
        render_sidebar(frame, sb_area, ws, &palette);
    }

    if let Some(tab) = ws.current_tab() {
        render_pane_node(
            frame,
            workspace_area,
            &tab.root,
            &tab.focused_pane,
            ws,
            &palette,
        );
        if tab.floating_shell_visible {
            let popup = centered_rect(78, 60, workspace_area);
            render_floating_shell(frame, popup, tab, &palette);
        }
    }

    if let Some(peek) = &ws.peek {
        let popup = centered_rect(70, 56, body);
        render_peek_overlay(frame, popup, peek, &palette);
    }

    if ws.show_help {
        let popup = centered_rect(68, 62, body);
        render_help_overlay(frame, popup, &palette);
    }

    render_status_bar(frame, root_chunks[2], ws, &palette);
}

fn render_tab_bar(frame: &mut Frame, area: Rect, ws: &WorkspaceState, p: &Palette) {
    let mut spans = vec![
        Span::styled(
            " JAIT ",
            Style::default()
                .fg(if ws.no_color { Color::Reset } else { Color::Rgb(15, 23, 42) })
                .bg(if ws.no_color { Color::Reset } else { p.accent })
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    for (idx, tab) in ws.tabs.iter().enumerate() {
        let active = idx == ws.active_tab;
        let label = format!(" {}:{} ", idx + 1, tab.title);
        let style = if active {
            Style::default()
                .fg(p.accent)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(p.muted)
        };
        spans.push(Span::styled(label, style));
        spans.push(Span::styled("│", Style::default().fg(p.border)));
    }
    if let Some(cue) = &ws.guide_cue {
        spans.push(Span::styled(
            format!("  [GUIDE -> {}] ", cue.target),
            Style::default()
                .fg(p.blocked)
                .add_modifier(Modifier::BOLD),
        ));
    }
    if ws.current_tab().is_some_and(|t| t.floating_shell_visible) {
        spans.push(Span::styled(
            " [SHELL:Alt+F] ",
            Style::default().fg(p.done).add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_sidebar(frame: &mut Frame, area: Rect, ws: &WorkspaceState, p: &Palette) {
    let border_style = if ws.sidebar_focused {
        Style::default().fg(p.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(p.border)
    };
    let block = Block::default()
        .title(Span::styled(
            " Workspace (Urgency) ",
            Style::default().fg(p.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(border_style);

    let items: Vec<ListItem> = if ws.sidebar_items.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "No active items",
            Style::default().fg(p.muted),
        )))]
    } else {
        ws.sidebar_items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let focused = ws.sidebar_focused && i == ws.sidebar_selected;
                let badge_style = Style::default()
                    .fg(p.urgency_color(item.urgency))
                    .add_modifier(Modifier::BOLD);
                let title_style = if focused {
                    Style::default()
                        .fg(p.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(p.text)
                };
                let prefix = if focused { "→ " } else { "  " };
                ListItem::new(vec![
                    Line::from(vec![
                        Span::raw(prefix),
                        Span::styled(item.urgency.badge(), badge_style),
                        Span::raw(" "),
                        Span::styled(item.title.clone(), title_style),
                    ]),
                    Line::from(vec![
                        Span::raw("      "),
                        Span::styled(item.subtitle.clone(), Style::default().fg(p.muted)),
                    ]),
                ])
            })
            .collect()
    };

    frame.render_widget(List::new(items).block(block), area);
}

fn render_pane_node(
    frame: &mut Frame,
    area: Rect,
    node: &PaneNode,
    focused_id: &str,
    ws: &WorkspaceState,
    p: &Palette,
) {
    match node {
        PaneNode::Leaf(id) => {
            if let Some(pane) = ws.panes.get(id) {
                render_pane(frame, area, pane, id == focused_id && !ws.sidebar_focused, ws, p);
            }
        }
        PaneNode::Split {
            direction,
            ratio,
            first,
            second,
        } => {
            let dir = match direction {
                SplitDirection::Horizontal => Direction::Horizontal,
                SplitDirection::Vertical => Direction::Vertical,
            };
            let chunks = Layout::default()
                .direction(dir)
                .constraints([
                    Constraint::Percentage(*ratio),
                    Constraint::Percentage(100u16.saturating_sub(*ratio)),
                ])
                .split(area);
            render_pane_node(frame, chunks[0], first, focused_id, ws, p);
            render_pane_node(frame, chunks[1], second, focused_id, ws, p);
        }
    }
}

fn render_pane(
    frame: &mut Frame,
    area: Rect,
    pane: &Pane,
    focused: bool,
    ws: &WorkspaceState,
    p: &Palette,
) {
    let border_style = if focused {
        Style::default().fg(p.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(p.border)
    };
    let title = format!(" {} [{}] ", pane.title, pane.id);
    let block = Block::default()
        .title(Span::styled(
            title,
            if focused {
                Style::default().fg(p.accent).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(p.muted)
            },
        ))
        .borders(Borders::ALL)
        .border_style(border_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    match &pane.view {
        PaneView::Chat(chat) => {
            let approval_height = if chat.pending_approval.is_some() { 4 } else { 0 };
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Min(2),
                    Constraint::Length(approval_height),
                    Constraint::Length(3),
                ])
                .split(inner);

            let mut lines = Vec::new();
            for msg in &chat.messages {
                let (tag, color) = if msg.role == "user" {
                    ("you", p.accent)
                } else {
                    ("jait", p.done)
                };
                lines.push(Line::from(Span::styled(
                    format!("▸ {tag}"),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                )));
                for line in msg.content.lines() {
                    lines.push(Line::from(Span::styled(
                        format!("  {line}"),
                        Style::default().fg(p.text),
                    )));
                }
                lines.push(Line::from(""));
            }
            if !chat.streaming_reply.is_empty() {
                lines.push(Line::from(Span::styled(
                    "▸ jait (streaming)",
                    Style::default().fg(p.working).add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(Span::styled(
                    format!("  {}", chat.streaming_reply),
                    Style::default().fg(p.text),
                )));
            }
            if !chat.activity.is_empty() {
                lines.push(Line::from(Span::styled(
                    format!("  · {}", chat.activity),
                    Style::default().fg(p.muted),
                )));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .scroll((chat.scroll, 0)),
                chunks[0],
            );

            if let Some(card) = &chat.pending_approval {
                let appr_block = Block::default()
                    .title(Span::styled(
                        format!(" [!] APPROVAL REQUIRED: {} [{}] ", card.tool_name, card.risk.to_uppercase()),
                        Style::default().fg(p.blocked).add_modifier(Modifier::BOLD),
                    ))
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(p.blocked));
                let actions = if card.can_approve_forever {
                    "[a] Approve once   [f] Approve always   [r] Reject"
                } else {
                    "[a] Approve once   [r] Reject"
                };
                let body = Paragraph::new(vec![
                    Line::from(Span::styled(card.summary.clone(), Style::default().fg(p.text))),
                    Line::from(Span::styled(actions, Style::default().fg(p.blocked).add_modifier(Modifier::BOLD))),
                ])
                .block(appr_block);
                frame.render_widget(body, chunks[1]);
            }

            let draft_title = if chat.draft.is_empty() {
                " Message (Enter to send) "
            } else {
                " Message [DRAFT PROTECTED] "
            };
            let composer = Paragraph::new(if chat.draft.is_empty() {
                Line::from(Span::styled(
                    "Type a prompt or /command…",
                    Style::default().fg(p.muted),
                ))
            } else {
                Line::from(Span::styled(
                    format!("{}▏", chat.draft),
                    Style::default().fg(p.text),
                ))
            })
            .block(
                Block::default()
                    .title(Span::styled(draft_title, Style::default().fg(p.muted)))
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(if focused { p.accent } else { p.border })),
            );
            frame.render_widget(composer, chunks[2]);
        }
        PaneView::Terminal(term) => {
            let styled_rows = term.emulator.styled_rows();
            let lines: Vec<Line> = styled_rows
                .into_iter()
                .take(usize::from(inner.height))
                .map(|row| {
                    let spans: Vec<Span> = row
                        .into_iter()
                        .take(usize::from(inner.width))
                        .map(|cell| {
                            let style = if ws.no_color {
                                Style::default()
                            } else {
                                cell.style
                            };
                            Span::styled(cell.text, style)
                        })
                        .collect();
                    Line::from(spans)
                })
                .collect();
            frame.render_widget(Paragraph::new(lines), inner);
        }
        PaneView::Settings(settings) => {
            let (list_area, guide_area) = if ws.guide_cue.is_some() && inner.height >= 5 {
                let parts = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Min(3), Constraint::Length(3)])
                    .split(inner);
                (parts[0], Some(parts[1]))
            } else {
                (inner, None)
            };
            let mut items = Vec::new();
            for (idx, row) in settings.rows.iter().enumerate() {
                let is_guided = ws
                    .guide_cue
                    .as_ref()
                    .is_some_and(|cue| cue.target == row.id);
                let is_selected = idx == settings.selected;
                let marker = if is_guided || is_selected { "→ " } else { "  " };
                let label_style = if is_guided {
                    Style::default()
                        .fg(p.blocked)
                        .bg(p.guide_bg)
                        .add_modifier(Modifier::BOLD)
                } else if is_selected {
                    Style::default().fg(p.accent).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(p.text)
                };
                let value_style = if is_guided {
                    Style::default()
                        .fg(p.text)
                        .bg(p.guide_bg)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(p.muted)
                };
                let mut spans = vec![
                    Span::styled(format!("{marker}{:<18} ", row.label), label_style),
                    Span::styled(row.value.clone(), value_style),
                ];
                if is_guided {
                    spans.push(Span::styled(
                        "  [GUIDE]",
                        Style::default()
                            .fg(p.blocked)
                            .bg(p.guide_bg)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                items.push(ListItem::new(Line::from(spans)));
            }
            frame.render_widget(List::new(items), list_area);
            if let (Some(cue), Some(area)) = (&ws.guide_cue, guide_area) {
                let guide = Paragraph::new(Line::from(vec![
                    Span::styled(
                        "[GUIDE] ",
                        Style::default().fg(p.blocked).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(cue.explanation.clone(), Style::default().fg(p.blocked)),
                ]))
                .wrap(Wrap { trim: true });
                frame.render_widget(guide, area);
            }
        }
        PaneView::Approvals(approvals) => {
            let items: Vec<ListItem> = if approvals.items.is_empty() {
                vec![ListItem::new(Line::from(Span::styled(
                    "No pending approvals.",
                    Style::default().fg(p.done),
                )))]
            } else {
                approvals
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let prefix = if i == approvals.selected { "→ " } else { "  " };
                        ListItem::new(Line::from(vec![
                            Span::styled(prefix, Style::default().fg(p.accent)),
                            Span::styled(
                                format!("[!] {} ", item.tool_name),
                                Style::default().fg(p.blocked).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(item.summary.clone(), Style::default().fg(p.text)),
                        ]))
                    })
                    .collect()
            };
            frame.render_widget(List::new(items), inner);
        }
        PaneView::Threads(threads) => {
            let items: Vec<ListItem> = threads
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let prefix = if i == threads.selected { "→ " } else { "  " };
                    ListItem::new(Line::from(vec![
                        Span::raw(prefix),
                        Span::styled(
                            item.urgency.badge(),
                            Style::default().fg(p.urgency_color(item.urgency)),
                        ),
                        Span::raw(" "),
                        Span::styled(item.title.clone(), Style::default().fg(p.text)),
                        Span::styled(format!(" · {}", item.subtitle), Style::default().fg(p.muted)),
                    ]))
                })
                .collect();
            frame.render_widget(List::new(items), inner);
        }
        PaneView::FilePreview(preview) => {
            let lines: Vec<Line> = preview
                .lines
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    Line::from(vec![
                        Span::styled(format!("{:>4} │ ", i + 1), Style::default().fg(p.muted)),
                        Span::styled(text.clone(), Style::default().fg(p.text)),
                    ])
                })
                .collect();
            frame.render_widget(Paragraph::new(lines).scroll((preview.scroll, 0)), inner);
        }
    }
}

fn render_floating_shell(
    frame: &mut Frame,
    area: Rect,
    tab: &crate::workspace::TabState,
    p: &Palette,
) {
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(Span::styled(
            format!(" Floating Shell ({}) · Alt+F / Esc to hide ", tab.floating_shell.shell_label),
            Style::default().fg(p.done).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(p.done));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines: Vec<Line> = tab
        .floating_shell
        .emulator
        .plain_lines()
        .into_iter()
        .take(usize::from(inner.height))
        .map(Line::from)
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_peek_overlay(frame: &mut Frame, area: Rect, peek: &PeekOverlay, p: &Palette) {
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(Span::styled(
            format!(
                " PEEK (Observe-Only) {} {} [{}] · Esc closes ",
                peek.urgency.badge(),
                peek.title,
                peek.kind
            ),
            Style::default()
                .fg(p.urgency_color(peek.urgency))
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(p.accent));
    let lines: Vec<Line> = peek
        .lines
        .iter()
        .map(|l| Line::from(Span::styled(l.clone(), Style::default().fg(p.text))))
        .collect();
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: false }),
        area,
    );
}

fn render_help_overlay(frame: &mut Frame, area: Rect, p: &Palette) {
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(Span::styled(
            " Jait TUI Shortcuts (Esc closes · Ctrl+\\ resets defaults) ",
            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(p.accent));
    let lines = vec![
        Line::from("  Alt+\\ / Alt+-    Split pane horizontally / vertically"),
        Line::from("  Alt+Tab / Alt+W  Focus next pane / Close pane"),
        Line::from("  Alt+T / Alt+[/]  New tab / Previous & Next tab"),
        Line::from("  Alt+S / Alt+1    Toggle sidebar / Focus sidebar"),
        Line::from("  Alt+P            Observe-only Peek overlay"),
        Line::from("  Alt+F            Toggle persistent floating shell"),
        Line::from("  Alt+A / Alt+,    Open Approvals / Settings pane"),
        Line::from("  Ctrl+\\           Unbindable reset layout & keybindings"),
        Line::from("  Ctrl+Q           Quit Jait TUI"),
    ];
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_status_bar(frame: &mut Frame, area: Rect, ws: &WorkspaceState, p: &Palette) {
    let conn_style = if ws.connected {
        Style::default().fg(p.done)
    } else {
        Style::default().fg(p.blocked)
    };
    let conn_dot = if ws.connected { "●" } else { "○" };
    let msg = ws.status_banner.as_deref().unwrap_or(
        "Alt+\\ split · Alt+F shell · Alt+P peek · F1 help · Ctrl+\\ reset",
    );
    let line = Line::from(vec![
        Span::styled(format!(" {conn_dot} {} ", ws.gateway_label), conn_style),
        Span::styled("│ ", Style::default().fg(p.border)),
        Span::styled(msg, Style::default().fg(p.muted)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

/// Deterministic `TestBackend` snapshot for `tui.snapshot` agent self-verification.
pub fn render_snapshot(ws: &WorkspaceState, width: u16, height: u16) -> TuiSnapshot {
    let w = width.clamp(40, 300);
    let h = height.clamp(12, 120);
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).expect("test backend terminal");
    terminal
        .draw(|frame| draw(frame, ws))
        .expect("draw snapshot");
    let buf = terminal.backend().buffer();
    let mut lines = Vec::with_capacity(usize::from(h));
    for y in 0..h {
        let mut row = String::with_capacity(usize::from(w));
        for x in 0..w {
            row.push_str(buf[(x, y)].symbol());
        }
        lines.push(row.trim_end().to_owned());
    }
    TuiSnapshot {
        width: w,
        height: h,
        active_tab: ws.current_tab().map(|t| t.title.clone()),
        focused_pane: ws.focused_pane_id().map(str::to_owned),
        sidebar_visible: ws.sidebar_visible,
        peek_open: ws.peek.is_some(),
        floating_shell_visible: ws.current_tab().is_some_and(|t| t.floating_shell_visible),
        guide_target: ws.guide_cue.as_ref().map(|g| g.target.clone()),
        lines,
    }
}

fn color_to_rgb(color: Color, default_rgb: [u8; 3]) -> [u8; 3] {
    match color {
        Color::Rgb(r, g, b) => [r, g, b],
        Color::Reset => default_rgb,
        Color::Black | Color::Indexed(0) => [15, 23, 42],
        Color::Red | Color::Indexed(1) => [248, 113, 113],
        Color::Green | Color::Indexed(2) => [74, 222, 128],
        Color::Yellow | Color::Indexed(3) => [251, 191, 36],
        Color::Blue | Color::Indexed(4) => [96, 165, 250],
        Color::Magenta | Color::Indexed(5) => [192, 132, 252],
        Color::Cyan | Color::Indexed(6) => [56, 189, 248],
        Color::Gray | Color::Indexed(7) => [226, 232, 240],
        Color::DarkGray | Color::Indexed(8) => [100, 116, 139],
        Color::LightRed | Color::Indexed(9) => [252, 165, 165],
        Color::LightGreen | Color::Indexed(10) => [134, 239, 172],
        Color::LightYellow | Color::Indexed(11) => [253, 224, 71],
        Color::LightBlue | Color::Indexed(12) => [147, 197, 253],
        Color::LightMagenta | Color::Indexed(13) => [216, 180, 254],
        Color::LightCyan | Color::Indexed(14) => [103, 232, 249],
        Color::White | Color::Indexed(15) => [248, 250, 252],
        Color::Indexed(_) => default_rgb,
    }
}

/// Export the exact rendered `ratatui` cell buffer with RGB colors for visual PNG rendering.
pub fn export_styled_frame(ws: &WorkspaceState, width: u16, height: u16) -> ExportedFrame {
    let w = width.clamp(40, 300);
    let h = height.clamp(12, 120);
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).expect("test backend terminal");
    terminal
        .draw(|frame| draw(frame, ws))
        .expect("draw exported frame");
    let buf = terminal.backend().buffer();
    let default_fg = [241, 245, 249];
    let default_bg = [15, 23, 42];
    let mut rows = Vec::with_capacity(usize::from(h));
    for y in 0..h {
        let mut row = Vec::with_capacity(usize::from(w));
        for x in 0..w {
            let cell = &buf[(x, y)];
            row.push(ExportedCell {
                ch: cell.symbol().to_owned(),
                fg: color_to_rgb(cell.fg, default_fg),
                bg: color_to_rgb(cell.bg, default_bg),
                bold: cell.modifier.contains(Modifier::BOLD),
            });
        }
        rows.push(row);
    }
    ExportedFrame {
        width: w,
        height: h,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_demo_workspace_with_sidebar_approval_terminal_and_guide_cue() {
        let ws = WorkspaceState::demo_workspace();
        let snap = render_snapshot(&ws, 140, 38);
        let text = snap.lines.join("\n");
        assert!(text.contains("JAIT"));
        assert!(text.contains("APPROVAL REQUIRED"));
        assert!(text.contains("[!]"));
        assert!(text.contains("[GUIDE]"));
        assert!(text.contains("Terminal"));
    }

    #[test]
    fn renders_distinguishable_markers_when_no_color_is_set() {
        let mut ws = WorkspaceState::demo_workspace();
        ws.no_color = true;
        let snap = render_snapshot(&ws, 120, 34);
        let text = snap.lines.join("\n");
        assert!(text.contains("[!]"));
        assert!(text.contains("[X]"));
        assert!(text.contains("[GUIDE]"));
    }
}
