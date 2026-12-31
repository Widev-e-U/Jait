//! Multi-pane workspace state machine for `jait-tui`.

use crate::config::{ConfigManager, LayoutNodeSpec, TuiAction, TuiLayoutConfig, is_emergency_reset};
use crate::emulator::{TerminalEmulator, Vt100Emulator};
use crossterm::event::{KeyCode, KeyEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Urgency level ordered strictly `Blocked > Error > Done > Working > Idle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    Idle = 0,
    Working = 1,
    Done = 2,
    Error = 3,
    Blocked = 4,
}

impl Urgency {
    /// Text-only badge readable even under `NO_COLOR=1`.
    pub fn badge(self) -> &'static str {
        match self {
            Self::Blocked => "[!]",
            Self::Error => "[X]",
            Self::Done => "[+]",
            Self::Working => "[~]",
            Self::Idle => "[.]",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Blocked => "blocked",
            Self::Error => "error",
            Self::Done => "done",
            Self::Working => "working",
            Self::Idle => "idle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarKind {
    Approval,
    Chat,
    Thread,
    Terminal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarItem {
    pub id: String,
    pub kind: SidebarKind,
    pub title: String,
    pub subtitle: String,
    pub urgency: Urgency,
    pub order_hint: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDirection {
    Horizontal,
    Vertical,
}

/// Recursive binary split tree for panes inside a tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneNode {
    Leaf(String),
    Split {
        direction: SplitDirection,
        ratio: u16,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

impl PaneNode {
    pub fn leaf_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves(&self, out: &mut Vec<String>) {
        match self {
            Self::Leaf(id) => out.push(id.clone()),
            Self::Split { first, second, .. } => {
                first.collect_leaves(out);
                second.collect_leaves(out);
            }
        }
    }

    pub fn split_leaf(
        &mut self,
        target_id: &str,
        new_id: String,
        direction: SplitDirection,
        ratio: u16,
    ) -> bool {
        match self {
            Self::Leaf(id) if id == target_id => {
                let existing = id.clone();
                *self = Self::Split {
                    direction,
                    ratio: ratio.clamp(15, 85),
                    first: Box::new(Self::Leaf(existing)),
                    second: Box::new(Self::Leaf(new_id)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split_leaf(target_id, new_id.clone(), direction, ratio)
                    || second.split_leaf(target_id, new_id, direction, ratio)
            }
        }
    }

    pub fn resize_parent_of(&mut self, target_id: &str, ratio: u16) -> bool {
        match self {
            Self::Leaf(_) => false,
            Self::Split {
                ratio: current,
                first,
                second,
                ..
            } => {
                let direct_hit = matches!(first.as_ref(), Self::Leaf(id) if id == target_id)
                    || matches!(second.as_ref(), Self::Leaf(id) if id == target_id);
                if direct_hit {
                    *current = ratio.clamp(15, 85);
                    true
                } else {
                    first.resize_parent_of(target_id, ratio)
                        || second.resize_parent_of(target_id, ratio)
                }
            }
        }
    }

    /// Removes `target_id`, collapsing its parent split into its remaining sibling.
    pub fn remove_leaf(self, target_id: &str) -> (Option<Self>, bool) {
        match self {
            Self::Leaf(id) => {
                if id == target_id {
                    (None, true)
                } else {
                    (Some(Self::Leaf(id)), false)
                }
            }
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let (next_first, removed_first) = first.remove_leaf(target_id);
                if removed_first {
                    return match next_first {
                        Some(f) => (
                            Some(Self::Split {
                                direction,
                                ratio,
                                first: Box::new(f),
                                second,
                            }),
                            true,
                        ),
                        None => (Some(*second), true),
                    };
                }
                let (next_second, removed_second) = second.remove_leaf(target_id);
                if removed_second {
                    return match next_second {
                        Some(s) => (
                            Some(Self::Split {
                                direction,
                                ratio,
                                first: Box::new(next_first.unwrap()),
                                second: Box::new(s),
                            }),
                            true,
                        ),
                        None => (next_first, true),
                    };
                }
                (
                    Some(Self::Split {
                        direction,
                        ratio,
                        first: Box::new(next_first.unwrap()),
                        second: Box::new(next_second.unwrap()),
                    }),
                    false,
                )
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessageEntry {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineApprovalCard {
    pub id: String,
    pub tool_name: String,
    pub summary: String,
    pub risk: String,
    pub can_approve_forever: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ChatPaneState {
    pub session_id: String,
    pub messages: Vec<ChatMessageEntry>,
    pub streaming_reply: String,
    pub draft: String,
    pub activity: String,
    pub pending_approval: Option<InlineApprovalCard>,
    pub scroll: u16,
}

pub struct TerminalPaneState {
    pub terminal_id: String,
    pub shell_label: String,
    pub size_leader: bool,
    pub emulator: Box<dyn TerminalEmulator>,
}

impl TerminalPaneState {
    pub fn new(terminal_id: impl Into<String>, shell_label: impl Into<String>) -> Self {
        Self {
            terminal_id: terminal_id.into(),
            shell_label: shell_label.into(),
            size_leader: true,
            emulator: Box::new(Vt100Emulator::new(90, 26, 2000)),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ApprovalsPaneState {
    pub items: Vec<InlineApprovalCard>,
    pub selected: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ThreadsPaneState {
    pub items: Vec<SidebarItem>,
    pub selected: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingRow {
    pub id: String,
    pub label: String,
    pub value: String,
    pub safe_activate: bool,
}

#[derive(Clone, Debug)]
pub struct SettingsPaneState {
    pub rows: Vec<SettingRow>,
    pub selected: usize,
}

impl Default for SettingsPaneState {
    fn default() -> Self {
        Self {
            rows: vec![
                SettingRow {
                    id: "provider".into(),
                    label: "Provider".into(),
                    value: "jait (native)".into(),
                    safe_activate: true,
                },
                SettingRow {
                    id: "model".into(),
                    label: "Model".into(),
                    value: "claude-sonnet-4".into(),
                    safe_activate: true,
                },
                SettingRow {
                    id: "effort".into(),
                    label: "Reasoning effort".into(),
                    value: "high".into(),
                    safe_activate: true,
                },
                SettingRow {
                    id: "mode".into(),
                    label: "Chat mode".into(),
                    value: "agent · supervised".into(),
                    safe_activate: true,
                },
                SettingRow {
                    id: "layout".into(),
                    label: "Layout preset".into(),
                    value: "~/.jait/tui-layout.json".into(),
                    safe_activate: true,
                },
                SettingRow {
                    id: "keybindings".into(),
                    label: "Keybindings".into(),
                    value: "~/.jait/tui-keys.json".into(),
                    safe_activate: true,
                },
            ],
            selected: 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FilePreviewState {
    pub path: String,
    pub lines: Vec<String>,
    pub scroll: u16,
}

pub enum PaneView {
    Chat(ChatPaneState),
    Terminal(TerminalPaneState),
    Approvals(ApprovalsPaneState),
    Threads(ThreadsPaneState),
    Settings(SettingsPaneState),
    FilePreview(FilePreviewState),
}

impl PaneView {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Chat(_) => "chat",
            Self::Terminal(_) => "terminal",
            Self::Approvals(_) => "approvals",
            Self::Threads(_) => "threads",
            Self::Settings(_) => "settings",
            Self::FilePreview(_) => "file-preview",
        }
    }
}

pub struct Pane {
    pub id: String,
    pub title: String,
    pub view: PaneView,
}

pub struct TabState {
    pub id: String,
    pub title: String,
    pub root: PaneNode,
    pub focused_pane: String,
    pub floating_shell: TerminalPaneState,
    pub floating_shell_visible: bool,
}

/// Observe-only floating Peek overlay (never mutates panes or steals composer draft).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeekOverlay {
    pub kind: String,
    pub target_id: String,
    pub title: String,
    pub urgency: Urgency,
    pub lines: Vec<String>,
}

/// Distinct visual + text guide cue placed by `ui.show`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuideCue {
    pub target: String,
    pub explanation: String,
}

/// Events emitted by key handling so the outer runtime can talk to the gateway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceEvent {
    None,
    Quit,
    Takeover,
    ResetConfigs,
    SubmitChat { session_id: String, text: String },
    TerminalInput { terminal_id: String, data: String },
    ApproveDecision { request_id: String, approve: bool, forever: bool },
}

pub struct WorkspaceState {
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
    pub panes: HashMap<String, Pane>,
    pub sidebar_items: Vec<SidebarItem>,
    pub sidebar_visible: bool,
    pub sidebar_width: u16,
    pub sidebar_focused: bool,
    pub sidebar_selected: usize,
    pub peek: Option<PeekOverlay>,
    pub guide_cue: Option<GuideCue>,
    pub show_help: bool,
    pub status_banner: Option<String>,
    pub gateway_label: String,
    pub connected: bool,
    pub no_color: bool,
    pub user_typing: bool,
    next_id: u64,
}

impl WorkspaceState {
    pub fn from_layout(config: &TuiLayoutConfig) -> Self {
        let mut ws = Self {
            tabs: Vec::new(),
            active_tab: 0,
            panes: HashMap::new(),
            sidebar_items: Vec::new(),
            sidebar_visible: config.sidebar_visible,
            sidebar_width: config.sidebar_width.clamp(16, 60),
            sidebar_focused: false,
            sidebar_selected: 0,
            peek: None,
            guide_cue: None,
            show_help: false,
            status_banner: None,
            gateway_label: "local gateway".into(),
            connected: false,
            no_color: std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()),
            user_typing: false,
            next_id: 1,
        };
        ws.apply_layout(config);
        ws
    }

    fn alloc_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.next_id);
        self.next_id += 1;
        id
    }

    fn instantiate_node(&mut self, spec: &LayoutNodeSpec) -> PaneNode {
        match spec {
            LayoutNodeSpec::Leaf { view, title } => {
                let id = self.alloc_id(view);
                let pane = self.make_pane(id.clone(), view, title.clone());
                self.panes.insert(id.clone(), pane);
                PaneNode::Leaf(id)
            }
            LayoutNodeSpec::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let dir = if direction == "vertical" {
                    SplitDirection::Vertical
                } else {
                    SplitDirection::Horizontal
                };
                PaneNode::Split {
                    direction: dir,
                    ratio: (*ratio).clamp(15, 85),
                    first: Box::new(self.instantiate_node(first)),
                    second: Box::new(self.instantiate_node(second)),
                }
            }
        }
    }

    pub fn make_pane(&mut self, id: String, view_kind: &str, custom_title: Option<String>) -> Pane {
        let (default_title, view) = match view_kind {
            "terminal" => {
                let tid = self.alloc_id("term");
                let mut term = TerminalPaneState::new(tid, "bash");
                term.emulator
                    .process(b"\x1b[32mjait-term\x1b[0m \x1b[36m~/jait\x1b[0m $ ");
                ("Terminal", PaneView::Terminal(term))
            }
            "approvals" => ("Approvals", PaneView::Approvals(ApprovalsPaneState::default())),
            "threads" => ("Threads", PaneView::Threads(ThreadsPaneState::default())),
            "settings" => ("Settings", PaneView::Settings(SettingsPaneState::default())),
            "file-preview" => ("Preview", PaneView::FilePreview(FilePreviewState::default())),
            _ => (
                "Chat",
                PaneView::Chat(ChatPaneState {
                    session_id: "default".into(),
                    activity: "Ready".into(),
                    ..ChatPaneState::default()
                }),
            ),
        };
        Pane {
            id,
            title: custom_title.unwrap_or_else(|| default_title.to_owned()),
            view,
        }
    }

    pub fn apply_layout(&mut self, config: &TuiLayoutConfig) {
        self.sidebar_visible = config.sidebar_visible;
        self.sidebar_width = config.sidebar_width.clamp(16, 60);
        self.tabs.clear();
        self.panes.clear();
        for tab_spec in &config.tabs {
            let root = self.instantiate_node(&tab_spec.root);
            let focused_pane = root.leaf_ids().into_iter().next().unwrap_or_default();
            let tab_id = self.alloc_id("tab");
            let shell_id = self.alloc_id("float");
            let mut floating_shell = TerminalPaneState::new(shell_id, "floating-shell");
            floating_shell
                .emulator
                .process(b"\x1b[33m[floating shell]\x1b[0m $ ");
            self.tabs.push(TabState {
                id: tab_id,
                title: tab_spec.title.clone(),
                root,
                focused_pane,
                floating_shell,
                floating_shell_visible: false,
            });
        }
        self.active_tab = 0;
    }

    /// Sort sidebar items strictly by urgency (`blocked > error > done > working > idle`),
    /// then newest `order_hint`, then title.
    pub fn set_sidebar_items(&mut self, mut items: Vec<SidebarItem>) {
        items.sort_by(|a, b| {
            b.urgency
                .cmp(&a.urgency)
                .then_with(|| b.order_hint.cmp(&a.order_hint))
                .then_with(|| a.title.cmp(&b.title))
        });
        self.sidebar_items = items;
        if self.sidebar_selected >= self.sidebar_items.len() {
            self.sidebar_selected = self.sidebar_items.len().saturating_sub(1);
        }
    }

    pub fn current_tab(&self) -> Option<&TabState> {
        self.tabs.get(self.active_tab)
    }

    pub fn current_tab_mut(&mut self) -> Option<&mut TabState> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn focused_pane_id(&self) -> Option<&str> {
        self.current_tab().map(|t| t.focused_pane.as_str())
    }

    pub fn has_active_draft(&self) -> bool {
        self.panes.values().any(|pane| match &pane.view {
            PaneView::Chat(chat) => !chat.draft.trim().is_empty(),
            _ => false,
        })
    }

    pub fn split_focused(
        &mut self,
        direction: SplitDirection,
        view_kind: &str,
        title: Option<String>,
        ratio: u16,
        no_focus: bool,
    ) -> Result<String, String> {
        let target_pane = self
            .focused_pane_id()
            .ok_or_else(|| "No active tab.".to_owned())?
            .to_owned();
        let new_id = self.alloc_id(view_kind);
        let pane = self.make_pane(new_id.clone(), view_kind, title);
        let tab = self
            .current_tab_mut()
            .ok_or_else(|| "No active tab.".to_owned())?;
        if !tab.root.split_leaf(&target_pane, new_id.clone(), direction, ratio) {
            return Err("Could not split focused pane.".to_owned());
        }
        if !no_focus {
            tab.focused_pane = new_id.clone();
            self.sidebar_focused = false;
        }
        self.panes.insert(new_id.clone(), pane);
        Ok(new_id)
    }

    pub fn close_pane(&mut self, pane_id: Option<&str>) -> Result<String, String> {
        let tab = self
            .current_tab_mut()
            .ok_or_else(|| "No active tab.".to_owned())?;
        let target = pane_id
            .map(str::to_owned)
            .unwrap_or_else(|| tab.focused_pane.clone());
        let leaves = tab.root.leaf_ids();
        if leaves.len() <= 1 {
            return Err("Cannot close the last pane in a tab.".to_owned());
        }
        let old_root = std::mem::replace(&mut tab.root, PaneNode::Leaf(String::new()));
        let (next_root, removed) = old_root.remove_leaf(&target);
        tab.root = next_root.unwrap_or_else(|| PaneNode::Leaf(leaves[0].clone()));
        if !removed {
            return Err(format!("Pane \"{target}\" not found in active tab."));
        }
        if tab.focused_pane == target {
            tab.focused_pane = tab.root.leaf_ids().into_iter().next().unwrap_or_default();
        }
        self.panes.remove(&target);
        Ok(target)
    }

    pub fn focus_pane(&mut self, pane_id: &str) -> Result<(), String> {
        let tab = self
            .current_tab_mut()
            .ok_or_else(|| "No active tab.".to_owned())?;
        if !tab.root.leaf_ids().iter().any(|id| id == pane_id) {
            return Err(format!("Pane \"{pane_id}\" not found in active tab."));
        }
        tab.focused_pane = pane_id.to_owned();
        self.sidebar_focused = false;
        Ok(())
    }

    pub fn focus_cycle(&mut self, forward: bool) {
        let Some(tab) = self.current_tab_mut() else {
            return;
        };
        let leaves = tab.root.leaf_ids();
        if leaves.is_empty() {
            return;
        }
        let idx = leaves
            .iter()
            .position(|id| id == &tab.focused_pane)
            .unwrap_or(0);
        let next = if forward {
            (idx + 1) % leaves.len()
        } else {
            (idx + leaves.len() - 1) % leaves.len()
        };
        tab.focused_pane = leaves[next].clone();
        self.sidebar_focused = false;
    }

    pub fn create_tab(&mut self, title: String, view_kind: &str, no_focus: bool) -> String {
        let tab_id = self.alloc_id("tab");
        let pane_id = self.alloc_id(view_kind);
        let pane = self.make_pane(pane_id.clone(), view_kind, None);
        self.panes.insert(pane_id.clone(), pane);
        let shell_id = self.alloc_id("float");
        let mut floating_shell = TerminalPaneState::new(shell_id, "floating-shell");
        floating_shell
            .emulator
            .process(b"\x1b[33m[floating shell]\x1b[0m $ ");
        self.tabs.push(TabState {
            id: tab_id.clone(),
            title,
            root: PaneNode::Leaf(pane_id.clone()),
            focused_pane: pane_id,
            floating_shell,
            floating_shell_visible: false,
        });
        if !no_focus {
            self.active_tab = self.tabs.len() - 1;
        }
        tab_id
    }

    pub fn switch_tab(&mut self, tab_id: &str) -> Result<(), String> {
        let idx = self
            .tabs
            .iter()
            .position(|t| t.id == tab_id || t.title.eq_ignore_ascii_case(tab_id))
            .ok_or_else(|| format!("Tab \"{tab_id}\" not found."))?;
        self.active_tab = idx;
        Ok(())
    }

    pub fn rename_tab(&mut self, tab_id: Option<&str>, title: String) -> Result<(), String> {
        let tab = match tab_id {
            Some(id) => self
                .tabs
                .iter_mut()
                .find(|t| t.id == id)
                .ok_or_else(|| format!("Tab \"{id}\" not found."))?,
            None => self
                .current_tab_mut()
                .ok_or_else(|| "No active tab.".to_owned())?,
        };
        tab.title = title;
        Ok(())
    }

    pub fn close_tab(&mut self, tab_id: Option<&str>) -> Result<String, String> {
        if self.tabs.len() <= 1 {
            return Err("Cannot close the last workspace tab.".to_owned());
        }
        let idx = match tab_id {
            Some(id) => self
                .tabs
                .iter()
                .position(|t| t.id == id)
                .ok_or_else(|| format!("Tab \"{id}\" not found."))?,
            None => self.active_tab,
        };
        let removed = self.tabs.remove(idx);
        for leaf in removed.root.leaf_ids() {
            self.panes.remove(&leaf);
        }
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        Ok(removed.id)
    }

    pub fn toggle_floating_shell(&mut self) {
        if let Some(tab) = self.current_tab_mut() {
            tab.floating_shell_visible = !tab.floating_shell_visible;
        }
    }

    pub fn open_peek(&mut self, overlay: PeekOverlay) {
        self.peek = Some(overlay);
    }

    pub fn close_peek(&mut self) {
        self.peek = None;
    }

    /// Process a live keyboard event, enforcing emergency reset and immediate user takeover.
    pub fn handle_key(&mut self, key: KeyEvent, cfg: &mut ConfigManager) -> WorkspaceEvent {
        if is_emergency_reset(&key) {
            cfg.reset_defaults();
            self.apply_layout(&cfg.layout);
            self.peek = None;
            self.guide_cue = None;
            self.status_banner = Some("Reset TUI layout and keybindings to safe defaults.".into());
            return WorkspaceEvent::ResetConfigs;
        }

        // Pressing Esc immediately dismisses active guide cues, peek overlays, or help (user takeover).
        if key.code == KeyCode::Esc {
            if self.guide_cue.is_some() {
                self.guide_cue = None;
                self.status_banner = Some("Guidance stopped. You have control.".into());
                return WorkspaceEvent::Takeover;
            }
            if self.peek.is_some() {
                self.peek = None;
                return WorkspaceEvent::None;
            }
            if self.show_help {
                self.show_help = false;
                return WorkspaceEvent::None;
            }
            if let Some(tab) = self.current_tab_mut()
                && tab.floating_shell_visible
            {
                tab.floating_shell_visible = false;
                return WorkspaceEvent::None;
            }
        }

        if let Some(action) = cfg.resolve_action(&key) {
            let had_guide = self.guide_cue.take().is_some();
            match action {
                TuiAction::PaneSplitH => {
                    let _ = self.split_focused(SplitDirection::Horizontal, "terminal", None, 50, false);
                }
                TuiAction::PaneSplitV => {
                    let _ = self.split_focused(SplitDirection::Vertical, "terminal", None, 50, false);
                }
                TuiAction::PaneClose => {
                    let _ = self.close_pane(None);
                }
                TuiAction::PaneFocusNext => self.focus_cycle(true),
                TuiAction::PaneFocusPrev => self.focus_cycle(false),
                TuiAction::TabNew => {
                    let n = self.tabs.len() + 1;
                    self.create_tab(format!("Tab {n}"), "chat", false);
                }
                TuiAction::TabNext => {
                    if !self.tabs.is_empty() {
                        self.active_tab = (self.active_tab + 1) % self.tabs.len();
                    }
                }
                TuiAction::TabPrev => {
                    if !self.tabs.is_empty() {
                        self.active_tab = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
                    }
                }
                TuiAction::TabClose => {
                    let _ = self.close_tab(None);
                }
                TuiAction::SidebarToggle => {
                    self.sidebar_visible = !self.sidebar_visible;
                    if !self.sidebar_visible {
                        self.sidebar_focused = false;
                    }
                }
                TuiAction::SidebarFocus => {
                    self.sidebar_visible = true;
                    self.sidebar_focused = !self.sidebar_focused;
                }
                TuiAction::PeekToggle => {
                    if self.peek.is_some() {
                        self.peek = None;
                    } else if let Some(item) = self.sidebar_items.get(self.sidebar_selected).cloned() {
                        self.peek = Some(PeekOverlay {
                            kind: format!("{:?}", item.kind).to_ascii_lowercase(),
                            target_id: item.id,
                            title: item.title,
                            urgency: item.urgency,
                            lines: vec![
                                item.subtitle,
                                "Observe-only peek — press Esc to return to your workspace.".into(),
                            ],
                        });
                    }
                }
                TuiAction::FloatShellToggle => self.toggle_floating_shell(),
                TuiAction::ApprovalsOpen => {
                    let _ = self.split_focused(
                        SplitDirection::Vertical,
                        "approvals",
                        Some("Approvals".into()),
                        65,
                        false,
                    );
                }
                TuiAction::SettingsOpen => {
                    let _ = self.split_focused(
                        SplitDirection::Horizontal,
                        "settings",
                        Some("Settings".into()),
                        65,
                        false,
                    );
                }
                TuiAction::HelpToggle => self.show_help = !self.show_help,
                TuiAction::Quit => return WorkspaceEvent::Quit,
            }
            return if had_guide {
                WorkspaceEvent::Takeover
            } else {
                WorkspaceEvent::None
            };
        }

        if self.sidebar_focused {
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    if self.sidebar_selected > 0 {
                        self.sidebar_selected -= 1;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if self.sidebar_selected + 1 < self.sidebar_items.len() {
                        self.sidebar_selected += 1;
                    }
                }
                KeyCode::Enter => {
                    self.sidebar_focused = false;
                }
                _ => {}
            }
            return WorkspaceEvent::None;
        }

        // Route input to the focused pane (or visible floating shell).
        if let Some(tab) = self.current_tab_mut()
            && tab.floating_shell_visible
        {
            if let Some(bytes) = encode_key_to_pty(key) {
                tab.floating_shell.emulator.process(bytes.as_bytes());
                return WorkspaceEvent::TerminalInput {
                    terminal_id: tab.floating_shell.terminal_id.clone(),
                    data: bytes,
                };
            }
            return WorkspaceEvent::None;
        }

        let Some(focused) = self.focused_pane_id().map(str::to_owned) else {
            return WorkspaceEvent::None;
        };
        let Some(pane) = self.panes.get_mut(&focused) else {
            return WorkspaceEvent::None;
        };
        match &mut pane.view {
            PaneView::Chat(chat) => {
                if let Some(card) = &chat.pending_approval {
                    let req_id = card.id.clone();
                    match key.code {
                        KeyCode::Char('a') => {
                            chat.pending_approval = None;
                            return WorkspaceEvent::ApproveDecision {
                                request_id: req_id,
                                approve: true,
                                forever: false,
                            };
                        }
                        KeyCode::Char('f') if card.can_approve_forever => {
                            chat.pending_approval = None;
                            return WorkspaceEvent::ApproveDecision {
                                request_id: req_id,
                                approve: true,
                                forever: true,
                            };
                        }
                        KeyCode::Char('r') => {
                            chat.pending_approval = None;
                            return WorkspaceEvent::ApproveDecision {
                                request_id: req_id,
                                approve: false,
                                forever: false,
                            };
                        }
                        _ => {}
                    }
                }
                match key.code {
                    KeyCode::Char(c) => {
                        chat.draft.push(c);
                        self.user_typing = true;
                    }
                    KeyCode::Backspace => {
                        chat.draft.pop();
                        self.user_typing = !chat.draft.is_empty();
                    }
                    KeyCode::Enter => {
                        let text = chat.draft.trim().to_owned();
                        if !text.is_empty() {
                            chat.draft.clear();
                            self.user_typing = false;
                            chat.messages.push(ChatMessageEntry {
                                role: "user".into(),
                                content: text.clone(),
                            });
                            chat.activity = "Working…".into();
                            return WorkspaceEvent::SubmitChat {
                                session_id: chat.session_id.clone(),
                                text,
                            };
                        }
                    }
                    _ => {}
                }
            }
            PaneView::Terminal(term) => {
                if let Some(bytes) = encode_key_to_pty(key) {
                    return WorkspaceEvent::TerminalInput {
                        terminal_id: term.terminal_id.clone(),
                        data: bytes,
                    };
                }
            }
            PaneView::Settings(settings) => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    if settings.selected > 0 {
                        settings.selected -= 1;
                    }
                    if self.guide_cue.take().is_some() {
                        return WorkspaceEvent::Takeover;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if settings.selected + 1 < settings.rows.len() {
                        settings.selected += 1;
                    }
                    if self.guide_cue.take().is_some() {
                        return WorkspaceEvent::Takeover;
                    }
                }
                _ => {}
            },
            PaneView::Approvals(approvals) => match key.code {
                KeyCode::Up => {
                    if approvals.selected > 0 {
                        approvals.selected -= 1;
                    }
                }
                KeyCode::Down => {
                    if approvals.selected + 1 < approvals.items.len() {
                        approvals.selected += 1;
                    }
                }
                KeyCode::Char('a') | KeyCode::Char('r') => {
                    if let Some(item) = approvals.items.get(approvals.selected).cloned() {
                        approvals.items.remove(approvals.selected);
                        if approvals.selected >= approvals.items.len() {
                            approvals.selected = approvals.items.len().saturating_sub(1);
                        }
                        return WorkspaceEvent::ApproveDecision {
                            request_id: item.id,
                            approve: key.code == KeyCode::Char('a'),
                            forever: false,
                        };
                    }
                }
                _ => {}
            },
            PaneView::Threads(threads) => match key.code {
                KeyCode::Up => {
                    if threads.selected > 0 {
                        threads.selected -= 1;
                    }
                }
                KeyCode::Down => {
                    if threads.selected + 1 < threads.items.len() {
                        threads.selected += 1;
                    }
                }
                _ => {}
            },
            PaneView::FilePreview(preview) => match key.code {
                KeyCode::Up => preview.scroll = preview.scroll.saturating_sub(1),
                KeyCode::Down => preview.scroll = preview.scroll.saturating_add(1),
                _ => {}
            },
        }
        WorkspaceEvent::None
    }

    /// Build a rich sample workspace demonstrating sidebar urgency sorting,
    /// split Chat + live Terminal + Settings panes, inline approval card, and guide cue.
    pub fn demo_workspace() -> Self {
        let mut ws = Self::from_layout(&TuiLayoutConfig::default());
        ws.connected = true;
        ws.gateway_label = "localhost:8000 · ws?surface=tui".into();
        ws.set_sidebar_items(vec![
            SidebarItem {
                id: "appr-1".into(),
                kind: SidebarKind::Approval,
                title: "jait.terminal".into(),
                subtitle: "cargo test -p jait-tui".into(),
                urgency: Urgency::Blocked,
                order_hint: 100,
            },
            SidebarItem {
                id: "thr-review".into(),
                kind: SidebarKind::Thread,
                title: "PR #418 Review".into(),
                subtitle: "Ready for inspection".into(),
                urgency: Urgency::Done,
                order_hint: 90,
            },
            SidebarItem {
                id: "chat-main".into(),
                kind: SidebarKind::Chat,
                title: "TUI Upgrade".into(),
                subtitle: "Running test suite".into(),
                urgency: Urgency::Working,
                order_hint: 95,
            },
            SidebarItem {
                id: "thr-deploy".into(),
                kind: SidebarKind::Thread,
                title: "Canary Check".into(),
                subtitle: "Port probe timeout".into(),
                urgency: Urgency::Error,
                order_hint: 85,
            },
            SidebarItem {
                id: "chat-notes".into(),
                kind: SidebarKind::Chat,
                title: "Release Notes".into(),
                subtitle: "Idle · 12m ago".into(),
                urgency: Urgency::Idle,
                order_hint: 40,
            },
        ]);

        // Populate main chat pane and right-hand terminal pane.
        let leaves = ws.tabs[0].root.leaf_ids();
        if let Some(chat_pane) = leaves.first().and_then(|id| ws.panes.get_mut(id)) {
            chat_pane.title = "Chat · TUI Upgrade".into();
            if let PaneView::Chat(chat) = &mut chat_pane.view {
                chat.session_id = "sess_tui_upgrade".into();
                chat.messages = vec![
                    ChatMessageEntry {
                        role: "user".into(),
                        content: "Split a terminal beside chat and verify the new PTY holder survival tests.".into(),
                    },
                    ChatMessageEntry {
                        role: "assistant".into(),
                        content: "Opened a live Jait terminal pane on the right (noFocus). The PTY holder kept PID 48219 alive across the gateway disconnect/reconnect check. Ready to run the full workspace test suite once you approve below.".into(),
                    },
                ];
                chat.activity = "Waiting for your approval below…".into();
                chat.pending_approval = Some(InlineApprovalCard {
                    id: "req-418".into(),
                    tool_name: "jait.terminal".into(),
                    summary: "Run cargo test -p jait-tui in /home/jakob/jait".into(),
                    risk: "medium".into(),
                    can_approve_forever: true,
                });
            }
        }
        if let Some(term_id) = leaves.get(1).cloned() {
            if let Some(term_pane) = ws.panes.get_mut(&term_id) {
                term_pane.title = "Terminal · holder:48219 [SIZE LEADER]".into();
                if let PaneView::Terminal(term) = &mut term_pane.view {
                    term.emulator = Box::new(Vt100Emulator::new(56, 22, 1000));
                    term.emulator.process(concat!(
                        "\x1b[1;36m~/jait\x1b[0m (\x1b[35mmain\x1b[0m) $ \x1b[37mrun.mjs test -p jait-tui\x1b[0m\r\n",
                        "  \x1b[1;32mCompiling\x1b[0m jait-tui v0.1.0 (crates/tui)\r\n",
                        "   \x1b[1;32mFinished\x1b[0m `test` target(s) in 1.84s\r\n",
                        "    \x1b[1;32mRunning\x1b[0m unittests src/lib.rs\r\n",
                        "\r\n",
                        "test config::emergency_reset ... \x1b[32mok\x1b[0m\r\n",
                        "test config::invalid_reload_rollback ... \x1b[32mok\x1b[0m\r\n",
                        "test control::no_focus_preserves_draft ... \x1b[32mok\x1b[0m\r\n",
                        "test emulator::ansi_colors_and_resize ... \x1b[32mok\x1b[0m\r\n",
                        "test osc::osc7577_resume_vectors ... \x1b[32mok\x1b[0m\r\n",
                        "test render::no_color_markers ... \x1b[32mok\x1b[0m\r\n",
                        "test workspace::urgency_sort ... \x1b[32mok\x1b[0m\r\n",
                        "\r\n",
                        "test result: \x1b[1;32mok\x1b[0m. 11 passed; 0 failed\r\n",
                        "\x1b[1;36m~/jait\x1b[0m (\x1b[35mmain\x1b[0m) $ "
                    ).as_bytes());
                }
            }
            // Split the right side vertically to show a Settings panel with an active [GUIDE] cue!
            let _ = ws.focus_pane(&term_id);
            let _ = ws.split_focused(
                SplitDirection::Vertical,
                "settings",
                Some("Settings".into()),
                62,
                true,
            );
            if let Some(chat_id) = leaves.first() {
                let _ = ws.focus_pane(chat_id);
            }
        }
        ws.sidebar_width = 30;
        ws.create_tab("Threads".into(), "threads", true);
        ws.guide_cue = Some(GuideCue {
            target: "model".into(),
            explanation: "Press Enter on Model to switch models; Esc stops guidance.".into(),
        });
        ws
    }
}

fn encode_key_to_pty(key: KeyEvent) -> Option<String> {
    match key.code {
        KeyCode::Char(c) => Some(c.to_string()),
        KeyCode::Enter => Some("\r".to_owned()),
        KeyCode::Backspace => Some("\x7f".to_owned()),
        KeyCode::Tab => Some("\t".to_owned()),
        KeyCode::Up => Some("\x1b[A".to_owned()),
        KeyCode::Down => Some("\x1b[B".to_owned()),
        KeyCode::Right => Some("\x1b[C".to_owned()),
        KeyCode::Left => Some("\x1b[D".to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_sorts_strictly_by_urgency_order() {
        let mut ws = WorkspaceState::from_layout(&TuiLayoutConfig::default());
        ws.set_sidebar_items(vec![
            SidebarItem {
                id: "1".into(),
                kind: SidebarKind::Chat,
                title: "Idle".into(),
                subtitle: "".into(),
                urgency: Urgency::Idle,
                order_hint: 500,
            },
            SidebarItem {
                id: "2".into(),
                kind: SidebarKind::Thread,
                title: "Working".into(),
                subtitle: "".into(),
                urgency: Urgency::Working,
                order_hint: 10,
            },
            SidebarItem {
                id: "3".into(),
                kind: SidebarKind::Thread,
                title: "Done".into(),
                subtitle: "".into(),
                urgency: Urgency::Done,
                order_hint: 10,
            },
            SidebarItem {
                id: "4".into(),
                kind: SidebarKind::Thread,
                title: "Error".into(),
                subtitle: "".into(),
                urgency: Urgency::Error,
                order_hint: 10,
            },
            SidebarItem {
                id: "5".into(),
                kind: SidebarKind::Approval,
                title: "Blocked".into(),
                subtitle: "".into(),
                urgency: Urgency::Blocked,
                order_hint: 1,
            },
        ]);
        let order: Vec<Urgency> = ws.sidebar_items.iter().map(|i| i.urgency).collect();
        assert_eq!(
            order,
            vec![
                Urgency::Blocked,
                Urgency::Error,
                Urgency::Done,
                Urgency::Working,
                Urgency::Idle,
            ]
        );
    }

    #[test]
    fn split_and_close_panes_and_preserve_draft_on_no_focus() {
        let mut ws = WorkspaceState::from_layout(&TuiLayoutConfig::default());
        let focused = ws.focused_pane_id().unwrap().to_owned();
        if let Some(PaneView::Chat(chat)) = ws.panes.get_mut(&focused).map(|p| &mut p.view) {
            chat.draft = "unfinished prompt".into();
        }
        let added = ws
            .split_focused(SplitDirection::Vertical, "threads", None, 50, true)
            .unwrap();
        assert_eq!(ws.focused_pane_id(), Some(focused.as_str()));
        assert!(ws.has_active_draft());
        assert_eq!(ws.close_pane(Some(&added)).unwrap(), added);
    }
}
