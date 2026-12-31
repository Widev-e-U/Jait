//! Executes gateway `ui.control.request` commands against the live `WorkspaceState`.

use crate::config::{ConfigManager, TuiKeybindingsConfig, TuiLayoutConfig};
use crate::render::render_snapshot;
use crate::workspace::{GuideCue, PaneView, PeekOverlay, SplitDirection, Urgency, WorkspaceState};
use serde_json::{Value, json};

/// Apply one gateway UI/TUI control command and return `Ok(data)` or `Err(message)`.
pub fn handle_control_command(
    ws: &mut WorkspaceState,
    cfg: &mut ConfigManager,
    command: &str,
    params: &Value,
) -> Result<Value, String> {
    let no_focus = params
        .get("noFocus")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match command {
        "ui.inspect" => Ok(inspect_state(ws)),
        "ui.navigate" => {
            let target = params
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "ui.navigate requires target.".to_owned())?;
            let existing = ws
                .current_tab()
                .map(|t| t.root.leaf_ids())
                .unwrap_or_default()
                .into_iter()
                .find(|id| {
                    ws.panes
                        .get(id)
                        .is_some_and(|p| p.view.kind_name() == target)
                });
            let pane_id = if let Some(id) = existing {
                if !no_focus {
                    ws.focus_pane(&id)?;
                }
                id
            } else {
                ws.split_focused(SplitDirection::Horizontal, target, None, 60, no_focus)?
            };
            Ok(json!({
                "navigated": target,
                "paneId": pane_id,
                "noFocus": no_focus,
                "state": inspect_state(ws),
            }))
        }
        "ui.show" => {
            let target = params
                .get("target")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| "ui.show requires target.".to_owned())?;
            let explanation = params
                .get("explanation")
                .and_then(Value::as_str)
                .unwrap_or("Highlighted by Jait guide. Press Esc to take over.")
                .to_owned();
            // Highlight without mutating settings or stealing active focus/draft.
            ws.guide_cue = Some(GuideCue {
                target: target.to_owned(),
                explanation,
            });
            Ok(json!({
                "shown": target,
                "mutated": false,
                "state": inspect_state(ws),
            }))
        }
        "ui.activate" => {
            let target = params
                .get("target")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| "ui.activate requires target.".to_owned())?;
            let lower = target.to_ascii_lowercase();
            if ["approval", "approve", "reject", "consent", "secret", "password", "token"]
                .iter()
                .any(|f| lower.contains(f))
            {
                return Err(format!(
                    "Protected control \"{target}\" requires direct human interaction."
                ));
            }
            match target {
                "sidebar" => ws.sidebar_visible = !ws.sidebar_visible,
                "floating-shell" => ws.toggle_floating_shell(),
                "help" => ws.show_help = !ws.show_help,
                _ => {
                    // Safe navigation to a matching settings row (never auto-saves).
                    let mut matched = false;
                    for pane in ws.panes.values_mut() {
                        if let PaneView::Settings(settings) = &mut pane.view
                            && let Some(idx) = settings
                                .rows
                                .iter()
                                .position(|r| r.id == target && r.safe_activate)
                        {
                            settings.selected = idx;
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        return Err(format!(
                            "Unknown or non-activatable control \"{target}\". Inspect targets first."
                        ));
                    }
                }
            }
            Ok(json!({
                "activated": target,
                "state": inspect_state(ws),
            }))
        }
        "tui.pane" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| "tui.pane requires action.".to_owned())?;
            match action {
                "list" => Ok(json!({ "panes": list_panes(ws) })),
                "open" | "split" => {
                    let view = params
                        .get("view")
                        .and_then(Value::as_str)
                        .unwrap_or("terminal");
                    let direction = match params.get("direction").and_then(Value::as_str) {
                        Some("vertical") => SplitDirection::Vertical,
                        _ => SplitDirection::Horizontal,
                    };
                    let ratio = params
                        .get("ratio")
                        .and_then(Value::as_u64)
                        .unwrap_or(50)
                        .clamp(15, 85) as u16;
                    let title = params
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let id = ws.split_focused(direction, view, title, ratio, no_focus)?;
                    if view == "file-preview"
                        && let Some(path) = params.get("path").and_then(Value::as_str)
                        && let Some(PaneView::FilePreview(preview)) =
                            ws.panes.get_mut(&id).map(|p| &mut p.view)
                    {
                        preview.path = path.to_owned();
                    }
                    Ok(json!({
                        "paneId": id,
                        "focusedPane": ws.focused_pane_id(),
                        "noFocus": no_focus,
                    }))
                }
                "focus" => {
                    let pane_id = params
                        .get("paneId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "tui.pane focus requires paneId.".to_owned())?;
                    ws.focus_pane(pane_id)?;
                    Ok(json!({ "focusedPane": pane_id }))
                }
                "close" => {
                    let pane_id = params.get("paneId").and_then(Value::as_str);
                    let closed = ws.close_pane(pane_id)?;
                    Ok(json!({ "closed": closed, "focusedPane": ws.focused_pane_id() }))
                }
                "resize" => {
                    let pane_id = params
                        .get("paneId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| ws.focused_pane_id().map(str::to_owned))
                        .ok_or_else(|| "No focused pane.".to_owned())?;
                    let ratio = params
                        .get("ratio")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| "tui.pane resize requires ratio (15..85).".to_owned())?
                        .clamp(15, 85) as u16;
                    let tab = ws
                        .current_tab_mut()
                        .ok_or_else(|| "No active tab.".to_owned())?;
                    if !tab.root.resize_parent_of(&pane_id, ratio) {
                        return Err(format!("Pane \"{pane_id}\" is not inside a split."));
                    }
                    Ok(json!({ "paneId": pane_id, "ratio": ratio }))
                }
                "send" => {
                    let pane_id = params
                        .get("paneId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| ws.focused_pane_id().map(str::to_owned))
                        .ok_or_else(|| "No target pane.".to_owned())?;
                    let text = params
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| "tui.pane send requires non-empty text.".to_owned())?;
                    let pane = ws
                        .panes
                        .get_mut(&pane_id)
                        .ok_or_else(|| format!("Pane \"{pane_id}\" not found."))?;
                    match &mut pane.view {
                        PaneView::Terminal(term) => {
                            term.emulator.process(text.as_bytes());
                            Ok(json!({ "paneId": pane_id, "delivered": true }))
                        }
                        PaneView::Chat(chat) => {
                            if chat.pending_approval.is_some() {
                                return Err(
                                    "Chat pane has a pending approval; agent cannot send input."
                                        .to_owned(),
                                );
                            }
                            if !chat.draft.is_empty() {
                                return Err(
                                    "DRAFT_ACTIVE: Chat pane contains unsaved user input."
                                        .to_owned(),
                                );
                            }
                            chat.draft = text.to_owned();
                            Ok(json!({ "paneId": pane_id, "stagedDraft": true }))
                        }
                        PaneView::Approvals(_) => Err(
                            "Approvals pane is strictly human-controlled.".to_owned(),
                        ),
                        _ => Err("Target pane does not accept text input.".to_owned()),
                    }
                }
                other => Err(format!("Unsupported tui.pane action \"{other}\".")),
            }
        }
        "tui.tab" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| "tui.tab requires action.".to_owned())?;
            match action {
                "list" => {
                    let tabs: Vec<Value> = ws
                        .tabs
                        .iter()
                        .enumerate()
                        .map(|(idx, t)| {
                            json!({
                                "id": t.id,
                                "title": t.title,
                                "active": idx == ws.active_tab,
                                "focusedPane": t.focused_pane,
                                "paneCount": t.root.leaf_ids().len(),
                            })
                        })
                        .collect();
                    Ok(json!({ "tabs": tabs }))
                }
                "create" => {
                    let title = params
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("New Tab")
                        .to_owned();
                    let id = ws.create_tab(title, "chat", no_focus);
                    Ok(json!({ "tabId": id, "noFocus": no_focus }))
                }
                "switch" => {
                    let tab_id = params
                        .get("tabId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "tui.tab switch requires tabId.".to_owned())?;
                    ws.switch_tab(tab_id)?;
                    Ok(json!({ "activeTab": ws.current_tab().map(|t| &t.id) }))
                }
                "rename" => {
                    let title = params
                        .get("title")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| "tui.tab rename requires non-empty title.".to_owned())?
                        .to_owned();
                    let tab_id = params.get("tabId").and_then(Value::as_str);
                    ws.rename_tab(tab_id, title.clone())?;
                    Ok(json!({ "title": title }))
                }
                "close" => {
                    let tab_id = params.get("tabId").and_then(Value::as_str);
                    let closed = ws.close_tab(tab_id)?;
                    Ok(json!({ "closed": closed }))
                }
                other => Err(format!("Unsupported tui.tab action \"{other}\".")),
            }
        }
        "tui.peek" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| "tui.peek requires action.".to_owned())?;
            match action {
                "open" => {
                    let kind = params
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("thread")
                        .to_owned();
                    let target_id = params
                        .get("targetId")
                        .and_then(Value::as_str)
                        .unwrap_or("current")
                        .to_owned();
                    let title = params
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(&target_id)
                        .to_owned();
                    let lines = ws
                        .panes
                        .get(&target_id)
                        .map(|p| match &p.view {
                            PaneView::Terminal(t) => t.emulator.plain_lines(),
                            PaneView::Chat(c) => c
                                .messages
                                .iter()
                                .map(|m| format!("{}: {}", m.role, m.content))
                                .collect(),
                            _ => vec![format!("Previewing {}", p.title)],
                        })
                        .unwrap_or_else(|| {
                            vec![
                                format!("Observe-only peek on {kind} \"{target_id}\"."),
                                "Press Esc to dismiss.".into(),
                            ]
                        });
                    ws.open_peek(PeekOverlay {
                        kind,
                        target_id: target_id.clone(),
                        title,
                        urgency: Urgency::Working,
                        lines,
                    });
                    Ok(json!({ "peekOpen": true, "targetId": target_id }))
                }
                "close" => {
                    ws.close_peek();
                    Ok(json!({ "peekOpen": false }))
                }
                other => Err(format!("Unsupported tui.peek action \"{other}\".")),
            }
        }
        "tui.layout" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| "tui.layout requires action.".to_owned())?;
            let check_only = params
                .get("check")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match action {
                "get" => Ok(json!({
                    "layout": cfg.layout,
                    "keybindings": cfg.keys,
                    "lastError": cfg.last_error,
                })),
                "apply" => {
                    let layout: Option<TuiLayoutConfig> = match params.get("layout") {
                        Some(v) if !v.is_null() => Some(
                            serde_json::from_value(v.clone())
                                .map_err(|e| format!("Invalid layout JSON: {e}"))?,
                        ),
                        _ => None,
                    };
                    let keys: Option<TuiKeybindingsConfig> = match params.get("keybindings") {
                        Some(v) if !v.is_null() => Some(
                            serde_json::from_value(v.clone())
                                .map_err(|e| format!("Invalid keybindings JSON: {e}"))?,
                        ),
                        _ => None,
                    };
                    cfg.apply_configs(layout.clone(), keys, check_only)?;
                    if !check_only && layout.is_some() {
                        ws.apply_layout(&cfg.layout);
                    }
                    Ok(json!({
                        "valid": true,
                        "applied": !check_only,
                        "layout": cfg.layout,
                    }))
                }
                "reset" => {
                    if !check_only {
                        cfg.reset_defaults();
                        ws.apply_layout(&cfg.layout);
                    }
                    Ok(json!({
                        "reset": !check_only,
                        "layout": cfg.layout,
                    }))
                }
                other => Err(format!("Unsupported tui.layout action \"{other}\".")),
            }
        }
        "tui.snapshot" => {
            let width = params
                .get("width")
                .and_then(Value::as_u64)
                .unwrap_or(120)
                .clamp(40, 300) as u16;
            let height = params
                .get("height")
                .and_then(Value::as_u64)
                .unwrap_or(36)
                .clamp(12, 120) as u16;
            let snap = render_snapshot(ws, width, height);
            serde_json::to_value(snap).map_err(|e| e.to_string())
        }
        other => Err(format!("Unsupported UI control command \"{other}\".")),
    }
}

fn list_panes(ws: &WorkspaceState) -> Vec<Value> {
    let active_leaves = ws
        .current_tab()
        .map(|t| t.root.leaf_ids())
        .unwrap_or_default();
    let focused = ws.focused_pane_id().unwrap_or("");
    active_leaves
        .into_iter()
        .filter_map(|id| {
            let pane = ws.panes.get(&id)?;
            Some(json!({
                "id": pane.id,
                "title": pane.title,
                "view": pane.view.kind_name(),
                "focused": pane.id == focused,
            }))
        })
        .collect()
}

pub fn inspect_state(ws: &WorkspaceState) -> Value {
    json!({
        "surface": "tui",
        "activeTab": ws.current_tab().map(|t| &t.title),
        "focusedPane": ws.focused_pane_id(),
        "panes": list_panes(ws),
        "sidebarVisible": ws.sidebar_visible,
        "sidebarItems": ws.sidebar_items.len(),
        "peekOpen": ws.peek.is_some(),
        "floatingShellVisible": ws.current_tab().is_some_and(|t| t.floating_shell_visible),
        "hasDraft": ws.has_active_draft(),
        "guideCue": ws.guide_cue,
        "targets": ["provider", "model", "effort", "mode", "layout", "keybindings", "sidebar", "floating-shell"],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::ChatPaneState;

    #[test]
    fn snapshot_and_no_focus_preserve_draft() {
        let mut cfg = ConfigManager::default();
        let mut ws = WorkspaceState::from_layout(&cfg.layout);
        let chat_id = ws.focused_pane_id().unwrap().to_owned();
        if let Some(PaneView::Chat(ChatPaneState { draft, .. })) =
            ws.panes.get_mut(&chat_id).map(|p| &mut p.view)
        {
            *draft = "keep my unfinished text".into();
        }

        // Open a pane with noFocus: true -> focus and draft remain untouched.
        let opened = handle_control_command(
            &mut ws,
            &mut cfg,
            "tui.pane",
            &json!({ "action": "split", "view": "settings", "noFocus": true }),
        )
        .unwrap();
        assert_eq!(opened["focusedPane"], chat_id);
        assert!(ws.has_active_draft());

        // Dry-run layout check rejects invalid sidebar width without mutating config.
        let bad = handle_control_command(
            &mut ws,
            &mut cfg,
            "tui.layout",
            &json!({ "action": "apply", "check": true, "layout": { "sidebarWidth": 999, "tabs": [] } }),
        );
        assert!(bad.is_err());

        // Deterministic snapshot includes the rendered frame lines.
        let snap = handle_control_command(
            &mut ws,
            &mut cfg,
            "tui.snapshot",
            &json!({ "width": 100, "height": 30 }),
        )
        .unwrap();
        assert_eq!(snap["width"], 100);
        assert!(snap["lines"].as_array().unwrap().len() == 30);
    }

    #[test]
    fn refuses_activating_protected_controls() {
        let mut cfg = ConfigManager::default();
        let mut ws = WorkspaceState::from_layout(&cfg.layout);
        let err = handle_control_command(
            &mut ws,
            &mut cfg,
            "ui.activate",
            &json!({ "target": "approval.approve" }),
        )
        .unwrap_err();
        assert!(err.contains("Protected control"));
    }
}
