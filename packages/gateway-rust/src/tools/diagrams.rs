//! Mermaid chat results.
//!
//! Reference parity: `packages/gateway/src/tools/diagram-tools.ts` prepares Mermaid
//! source for display and nothing else. The former `architecture.generate` tool,
//! its project-file persistence, and the `architecture.update` UI command were
//! removed when the reference replaced the architecture page with floor plans
//! (see `tools/floorplan_tools.rs`). The WebSocket `architecture.render-result`
//! handler in `ws.rs` is retained because `packages/gateway/src/ws.ts` still
//! resolves pending architecture renders.
use crate::text::js_trim;
use serde_json::{Value, json};
use std::sync::LazyLock;
pub fn metadata() -> &'static Value {
    static VALUE: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("diagrams-metadata.json"))
            .expect("embedded tool definitions")
    });
    &VALUE
}
pub fn render_diagram(input: &Value) -> Value {
    let Some(diagram) = input["diagram"]
        .as_str()
        .filter(|s| !js_trim(s).is_empty() && s.encode_utf16().count() <= 20000)
    else {
        return json!({"ok":false,"message":"Provide Mermaid source between 1 and 20000 characters."});
    };
    let title = match input.get("title") {
        None => "Diagram",
        Some(Value::String(s)) if s.encode_utf16().count() <= 200 => {
            let s = js_trim(s);
            if s.is_empty() { "Diagram" } else { s }
        }
        _ => {
            return json!({"ok":false,"message":"Title must be a string of at most 200 characters."});
        }
    };
    json!({"ok":true,"message":"Mermaid source ready for display in chat.","data":{"kind":"mermaid-diagram","diagram":js_trim(diagram),"title":title}})
}
