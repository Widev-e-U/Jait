//! Gateway-native UI and TUI control tool definitions and dispatcher.
use crate::runtime::ui_control::UiControlHub;
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock};

pub const TOOL_NAMES: &[&str] = &[
    "ui.inspect",
    "ui.navigate",
    "ui.show",
    "ui.activate",
    "tui.pane",
    "tui.tab",
    "tui.peek",
    "tui.layout",
    "tui.snapshot",
];

pub fn definitions() -> &'static [Value] {
    static DEFS: LazyLock<Vec<Value>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("ui-control-metadata.json"))
            .expect("embedded ui control tool definitions")
    });
    &DEFS
}

pub async fn execute(
    hub: Option<&Arc<UiControlHub>>,
    user_id: &str,
    session_id: &str,
    tool_name: &str,
    input: &Value,
) -> Value {
    let Some(hub) = hub else {
        return json!({
            "ok": false,
            "message": "UI control hub is not active on this gateway."
        });
    };
    hub.dispatch(user_id, session_id, tool_name, input).await
}
