//! Declarative live-reloading JSON layout and keybinding configuration with
//! dry-run validation (`check`), automatic last-good rollback, and unbindable
//! emergency reset chords (`Ctrl+Alt+Shift+Esc` and `Ctrl+\`).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Named actions bindable in `tui-keys.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuiAction {
    PaneSplitH,
    PaneSplitV,
    PaneClose,
    PaneFocusNext,
    PaneFocusPrev,
    TabNew,
    TabNext,
    TabPrev,
    TabClose,
    SidebarToggle,
    SidebarFocus,
    PeekToggle,
    FloatShellToggle,
    ApprovalsOpen,
    SettingsOpen,
    HelpToggle,
    Quit,
}

/// Declarative split/leaf layout node stored in `~/.jait/tui-layout.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum LayoutNodeSpec {
    Leaf {
        view: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    Split {
        direction: String,
        #[serde(default = "default_ratio")]
        ratio: u16,
        first: Box<LayoutNodeSpec>,
        second: Box<LayoutNodeSpec>,
    },
}

fn default_ratio() -> u16 {
    50
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabLayoutSpec {
    pub title: String,
    pub root: LayoutNodeSpec,
}

/// Declarative workspace layout persisted at `~/.jait/tui-layout.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TuiLayoutConfig {
    #[serde(default = "default_true")]
    pub sidebar_visible: bool,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: u16,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default = "default_tabs")]
    pub tabs: Vec<TabLayoutSpec>,
}

fn default_true() -> bool {
    true
}

fn default_sidebar_width() -> u16 {
    28
}

fn default_accent() -> String {
    "cyan".to_owned()
}

fn default_tabs() -> Vec<TabLayoutSpec> {
    vec![TabLayoutSpec {
        title: "Workspace".to_owned(),
        root: LayoutNodeSpec::Split {
            direction: "horizontal".to_owned(),
            ratio: 58,
            first: Box::new(LayoutNodeSpec::Leaf {
                view: "chat".to_owned(),
                title: Some("Chat".to_owned()),
            }),
            second: Box::new(LayoutNodeSpec::Leaf {
                view: "terminal".to_owned(),
                title: Some("Terminal".to_owned()),
            }),
        },
    }]
}

impl Default for TuiLayoutConfig {
    fn default() -> Self {
        Self {
            sidebar_visible: default_true(),
            sidebar_width: default_sidebar_width(),
            accent: default_accent(),
            tabs: default_tabs(),
        }
    }
}

/// Declarative keybindings persisted at `~/.jait/tui-keys.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TuiKeybindingsConfig {
    /// Optional tmux-style prefix chord (default: `"ctrl+b"`).
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// Direct chords (e.g. `"alt+f"`, `"ctrl+p"`) mapped to named TUI actions.
    #[serde(default = "default_bindings")]
    pub bindings: BTreeMap<String, TuiAction>,
}

fn default_prefix() -> String {
    "ctrl+b".to_owned()
}

fn default_bindings() -> BTreeMap<String, TuiAction> {
    BTreeMap::from([
        ("alt+\\".to_owned(), TuiAction::PaneSplitH),
        ("alt+-".to_owned(), TuiAction::PaneSplitV),
        ("alt+w".to_owned(), TuiAction::PaneClose),
        ("alt+tab".to_owned(), TuiAction::PaneFocusNext),
        ("alt+t".to_owned(), TuiAction::TabNew),
        ("alt+]".to_owned(), TuiAction::TabNext),
        ("alt+[".to_owned(), TuiAction::TabPrev),
        ("alt+s".to_owned(), TuiAction::SidebarToggle),
        ("alt+1".to_owned(), TuiAction::SidebarFocus),
        ("alt+p".to_owned(), TuiAction::PeekToggle),
        ("alt+f".to_owned(), TuiAction::FloatShellToggle),
        ("alt+a".to_owned(), TuiAction::ApprovalsOpen),
        ("alt+,".to_owned(), TuiAction::SettingsOpen),
        ("f1".to_owned(), TuiAction::HelpToggle),
        ("ctrl+q".to_owned(), TuiAction::Quit),
    ])
}

impl Default for TuiKeybindingsConfig {
    fn default() -> Self {
        Self {
            prefix: default_prefix(),
            bindings: default_bindings(),
        }
    }
}

/// Unbindable emergency reset check (`Ctrl+Alt+Shift+Esc` or `Ctrl+\`).
/// Always bypasses user keymaps so a broken binding can never lock the user out.
pub fn is_emergency_reset(key: &KeyEvent) -> bool {
    let shift_ctrl_alt_esc = key.code == KeyCode::Esc
        && key.modifiers.contains(KeyModifiers::CONTROL)
        && key.modifiers.contains(KeyModifiers::ALT)
        && key.modifiers.contains(KeyModifiers::SHIFT);
    let ctrl_backslash = key.code == KeyCode::Char('\\')
        && key.modifiers.contains(KeyModifiers::CONTROL)
        && !key.modifiers.contains(KeyModifiers::ALT);
    shift_ctrl_alt_esc || ctrl_backslash
}

/// Canonical chord string for matching keybindings (e.g. `"alt+f"`, `"ctrl+q"`, `"f1"`).
pub fn format_chord(key: &KeyEvent) -> Option<String> {
    let mut parts = Vec::new();
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        parts.push("ctrl".to_owned());
    }
    if key.modifiers.contains(KeyModifiers::ALT) {
        parts.push("alt".to_owned());
    }
    if key.modifiers.contains(KeyModifiers::SHIFT)
        && !matches!(key.code, KeyCode::Char(_))
    {
        parts.push("shift".to_owned());
    }
    let code = match key.code {
        KeyCode::Char(c) => c.to_ascii_lowercase().to_string(),
        KeyCode::Tab => "tab".to_owned(),
        KeyCode::BackTab => "shift+tab".to_owned(),
        KeyCode::Enter => "enter".to_owned(),
        KeyCode::Esc => "esc".to_owned(),
        KeyCode::F(n) => format!("f{n}"),
        KeyCode::Left => "left".to_owned(),
        KeyCode::Right => "right".to_owned(),
        KeyCode::Up => "up".to_owned(),
        KeyCode::Down => "down".to_owned(),
        _ => return None,
    };
    parts.push(code);
    Some(parts.join("+"))
}

const VALID_VIEWS: &[&str] = &[
    "chat",
    "terminal",
    "approvals",
    "threads",
    "settings",
    "file-preview",
];

fn validate_node(node: &LayoutNodeSpec, depth: usize) -> Result<(), String> {
    if depth > 8 {
        return Err("Layout split depth exceeds maximum of 8.".to_owned());
    }
    match node {
        LayoutNodeSpec::Leaf { view, .. } => {
            if !VALID_VIEWS.contains(&view.as_str()) {
                return Err(format!(
                    "Unknown pane view \"{view}\". Expected one of: {}.",
                    VALID_VIEWS.join(", ")
                ));
            }
            Ok(())
        }
        LayoutNodeSpec::Split {
            direction,
            ratio,
            first,
            second,
        } => {
            if !matches!(direction.as_str(), "horizontal" | "vertical") {
                return Err(format!(
                    "Invalid split direction \"{direction}\". Expected \"horizontal\" or \"vertical\"."
                ));
            }
            if !(15..=85).contains(ratio) {
                return Err(format!(
                    "Invalid split ratio {ratio}. Expected between 15 and 85."
                ));
            }
            validate_node(first, depth + 1)?;
            validate_node(second, depth + 1)
        }
    }
}

/// Validate a declarative layout config (used for both live reload and dry-run `check`).
pub fn validate_layout(config: &TuiLayoutConfig) -> Result<(), String> {
    if !(16..=60).contains(&config.sidebar_width) {
        return Err(format!(
            "Invalid sidebarWidth {}. Expected between 16 and 60.",
            config.sidebar_width
        ));
    }
    if config.tabs.is_empty() || config.tabs.len() > 16 {
        return Err("Layout must define between 1 and 16 tabs.".to_owned());
    }
    for tab in &config.tabs {
        if tab.title.trim().is_empty() || tab.title.len() > 64 {
            return Err("Each tab must have a non-empty title (<= 64 chars).".to_owned());
        }
        validate_node(&tab.root, 0)?;
    }
    Ok(())
}

/// Validate a declarative keybinding config (rejects overriding emergency reset chords).
pub fn validate_keybindings(config: &TuiKeybindingsConfig) -> Result<(), String> {
    let prefix = config.prefix.trim().to_ascii_lowercase();
    if prefix.is_empty() || prefix.len() > 32 {
        return Err("Keybinding prefix must be a non-empty chord string.".to_owned());
    }
    for chord in config.bindings.keys() {
        let norm = chord.trim().to_ascii_lowercase();
        if norm.is_empty() || norm.len() > 40 {
            return Err(format!("Invalid keybinding chord \"{chord}\"."));
        }
        if matches!(
            norm.as_str(),
            "ctrl+alt+shift+esc" | "ctrl+shift+alt+esc" | "ctrl+\\"
        ) {
            return Err(format!(
                "Chord \"{chord}\" is reserved as the unbindable emergency reset shortcut."
            ));
        }
    }
    Ok(())
}

/// Manages live-reloading JSON layout and keybinding files with automatic last-good rollback.
#[derive(Clone, Debug)]
pub struct ConfigManager {
    layout_path: Option<PathBuf>,
    keys_path: Option<PathBuf>,
    layout_mtime: Option<SystemTime>,
    keys_mtime: Option<SystemTime>,
    pub layout: TuiLayoutConfig,
    pub keys: TuiKeybindingsConfig,
    pub last_error: Option<String>,
}

impl Default for ConfigManager {
    fn default() -> Self {
        Self {
            layout_path: None,
            keys_path: None,
            layout_mtime: None,
            keys_mtime: None,
            layout: TuiLayoutConfig::default(),
            keys: TuiKeybindingsConfig::default(),
            last_error: None,
        }
    }
}

impl ConfigManager {
    pub fn from_dir(dir: &Path) -> Self {
        let mut mgr = Self {
            layout_path: Some(dir.join("tui-layout.json")),
            keys_path: Some(dir.join("tui-keys.json")),
            ..Self::default()
        };
        mgr.reload_if_changed();
        mgr
    }

    /// Check file mtimes and reload; on any parse or validation failure, roll back to last-good.
    pub fn reload_if_changed(&mut self) -> bool {
        let mut changed = false;
        if let Some(path) = self.layout_path.clone()
            && let Ok(meta) = fs::metadata(&path)
            && let Ok(mtime) = meta.modified()
            && self.layout_mtime != Some(mtime)
        {
            self.layout_mtime = Some(mtime);
            match fs::read_to_string(&path)
                .map_err(|e| format!("Read layout failed: {e}"))
                .and_then(|raw| {
                    serde_json::from_str::<TuiLayoutConfig>(&raw)
                        .map_err(|e| format!("Invalid tui-layout.json: {e}"))
                })
                .and_then(|cfg| validate_layout(&cfg).map(|()| cfg))
            {
                Ok(next) => {
                    self.layout = next;
                    self.last_error = None;
                    changed = true;
                }
                Err(error) => {
                    self.last_error = Some(format!(
                        "{error} (kept last known good layout; Ctrl+\\ resets defaults)"
                    ));
                }
            }
        }
        if let Some(path) = self.keys_path.clone()
            && let Ok(meta) = fs::metadata(&path)
            && let Ok(mtime) = meta.modified()
            && self.keys_mtime != Some(mtime)
        {
            self.keys_mtime = Some(mtime);
            match fs::read_to_string(&path)
                .map_err(|e| format!("Read keybindings failed: {e}"))
                .and_then(|raw| {
                    serde_json::from_str::<TuiKeybindingsConfig>(&raw)
                        .map_err(|e| format!("Invalid tui-keys.json: {e}"))
                })
                .and_then(|cfg| validate_keybindings(&cfg).map(|()| cfg))
            {
                Ok(next) => {
                    self.keys = next;
                    self.last_error = None;
                    changed = true;
                }
                Err(error) => {
                    self.last_error = Some(format!(
                        "{error} (kept last known good keybindings; Ctrl+\\ resets defaults)"
                    ));
                }
            }
        }
        changed
    }

    /// Validate and optionally apply new layout / keybinding configs (supports dry-run `check`).
    pub fn apply_configs(
        &mut self,
        layout: Option<TuiLayoutConfig>,
        keys: Option<TuiKeybindingsConfig>,
        check_only: bool,
    ) -> Result<(), String> {
        if let Some(ref l) = layout {
            validate_layout(l)?;
        }
        if let Some(ref k) = keys {
            validate_keybindings(k)?;
        }
        if check_only {
            return Ok(());
        }
        if let Some(l) = layout {
            self.layout = l;
        }
        if let Some(k) = keys {
            self.keys = k;
        }
        self.last_error = None;
        Ok(())
    }

    /// Emergency reset back to safe built-in defaults.
    pub fn reset_defaults(&mut self) {
        self.layout = TuiLayoutConfig::default();
        self.keys = TuiKeybindingsConfig::default();
        self.last_error = None;
    }

    pub fn resolve_action(&self, key: &KeyEvent) -> Option<TuiAction> {
        let chord = format_chord(key)?;
        self.keys
            .bindings
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&chord))
            .map(|(_, action)| *action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn emergency_reset_is_unbindable_and_detected() {
        let mut bad = TuiKeybindingsConfig::default();
        bad.bindings.insert("ctrl+\\".into(), TuiAction::HelpToggle);
        assert!(validate_keybindings(&bad).is_err());

        let reset = KeyEvent::new(
            KeyCode::Esc,
            KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        assert!(is_emergency_reset(&reset));
        assert!(is_emergency_reset(&KeyEvent::new(
            KeyCode::Char('\\'),
            KeyModifiers::CONTROL
        )));
    }

    #[test]
    fn invalid_reload_rolls_back_to_last_good_config() {
        let dir = std::env::temp_dir().join(format!("jait-tui-cfg-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let layout_file = dir.join("tui-layout.json");
        let valid = TuiLayoutConfig {
            sidebar_width: 34,
            ..Default::default()
        };
        fs::write(&layout_file, serde_json::to_string_pretty(&valid).unwrap()).unwrap();
        let mut mgr = ConfigManager::from_dir(&dir);
        assert_eq!(mgr.layout.sidebar_width, 34);
        assert!(mgr.last_error.is_none());

        std::thread::sleep(Duration::from_millis(20));
        fs::write(&layout_file, "{ \"sidebarWidth\": 999 }").unwrap();
        mgr.reload_if_changed();
        // Kept last-good width and recorded rollback diagnostic.
        assert_eq!(mgr.layout.sidebar_width, 34);
        assert!(mgr.last_error.as_deref().unwrap_or("").contains("kept last known good"));

        let _ = fs::remove_dir_all(&dir);
    }
}
