//! Shared JSON boundaries for native tool adapters. Authorization stays with each caller.
use super::core_io::HostError;
use super::validate::{ToolInput, validate_tool_input};
use crate::contracts::bounded_json::Utf16Text;
use serde_json::{Value, json};

pub(super) fn success(message: impl Into<String>, data: Value) -> Value {
    json!({ "ok": true, "message": message.into(), "data": data })
}

pub(super) fn fail(message: impl Into<String>) -> Value {
    json!({ "ok": false, "message": message.into() })
}

/// A stale flag cannot clear a cancellation reported by the other source.
pub(super) fn cancelled(context: &Value) -> bool {
    context["aborted"] == true || context["signal"]["aborted"] == true
}

/// Lookup for fixed names in embedded metadata. Dynamic dispatch checks names first.
pub(super) fn definition(metadata: &'static Value, name: &str) -> &'static Value {
    metadata
        .as_array()
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == name))
        .unwrap_or_else(|| panic!("missing tool definition: {name}"))
}

pub(super) fn validate_with(
    schema: &Value,
    input: &Value,
    invalid: impl FnOnce(&[Utf16Text]) -> String,
) -> Result<ToolInput, String> {
    let mut typed = ToolInput::new(input);
    let validation = validate_tool_input(schema, &mut typed)
        .map_err(|error| format!("Invalid input: {}", error.name))?;
    if !validation.valid {
        return Err(invalid(&validation.errors));
    }
    Ok(typed)
}

pub(super) fn validation_details(errors: &[Utf16Text], separator: &str) -> String {
    errors
        .iter()
        .map(|error| String::from_utf16_lossy(&error.0))
        .collect::<Vec<_>>()
        .join(separator)
}

pub(super) fn validated(definition: &Value, input: &Value) -> Result<Value, Value> {
    validate_with(&definition["parameters"], input, |errors| {
        format!(
            "Input validation failed: {}",
            validation_details(errors, "; ")
        )
    })
    .map(|typed| typed.value())
    .map_err(fail)
}

/// Computer, OS control and elevated commands report only the first validation error.
pub(super) fn validated_first(definition: &Value, input: &Value) -> Result<Value, String> {
    validate_with(&definition["parameters"], input, |errors| {
        errors
            .first()
            .map(|error| String::from_utf16_lossy(&error.0))
            .unwrap_or_else(|| {
                format!(
                    "Invalid input for {}.",
                    definition["name"].as_str().unwrap_or_default()
                )
            })
    })
    .map(|typed| typed.value())
}

/// Some ports throw a plain string or null. Preserve their legacy fallback.
pub(super) fn error_text(error: HostError) -> String {
    match error {
        HostError::Error(message) | HostError::Thrown(Value::String(message)) => message,
        HostError::Thrown(Value::Null) => "Host error".into(),
        HostError::Thrown(other) => other.to_string(),
    }
}

/// Structured hosts expose a message property on thrown objects.
pub(super) fn host_error_message(error: HostError) -> String {
    match error {
        HostError::Error(message) => message,
        HostError::Thrown(value) => value
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{
        core_jait::JaitPort, preview_tools::PreviewTools, redeploy_tools::RedeployTools,
        sandbox_tools::SandboxTools,
    };
    use std::sync::Arc;

    #[tokio::test]
    async fn either_abort_flag_prevents_dispatch() {
        let host: JaitPort<()> = Arc::new(|method, _, _| panic!("cancelled call reached {method}"));
        let preview = PreviewTools { host: host.clone() };
        let sandbox = SandboxTools { host: host.clone() };
        let redeploy = RedeployTools { host };
        for (outer, signal) in [(false, true), (true, false)] {
            let context =
                json!({"aborted": outer, "signal": {"aborted": signal}, "sessionId": "s"});
            let input = json!({});
            let expected = json!({"ok":false, "message":"Cancelled"});
            assert_eq!(preview.stop(&input, &context, &()).await, expected);
            assert_eq!(sandbox.windows_start(&input, &context, &()).await, expected);
            assert_eq!(redeploy.redeploy(&input, &context, &()).await, expected);
        }
        assert!(!cancelled(
            &json!({"aborted":false, "signal":{"aborted":false}})
        ));
    }

    #[test]
    fn validation_preserves_coercion_and_error_styles() {
        let tool = json!({"parameters":{"required":["n","x"],"properties":{"n":{"type":"number"},"x":{"type":"string"}}}});
        let input = json!({"n":"7","x":"abc"});
        assert_eq!(validated(&tool, &input).unwrap(), json!({"n":7,"x":"abc"}));
        assert_eq!(input["n"], "7");
        assert_eq!(
            validated_first(&tool, &json!({})).unwrap_err(),
            "Missing required property: n"
        );
        assert_eq!(
            validated(&tool, &json!({})).unwrap_err(),
            fail(
                "Input validation failed: Missing required property: n; Missing required property: x"
            )
        );
        assert_eq!(
            validated(&json!({}), &input).unwrap_err(),
            fail("Invalid input: TypeError")
        );
    }

    #[test]
    fn host_error_styles_remain_distinct() {
        let error = HostError::Thrown(json!({"message":"offline"}));
        assert_eq!(host_error_message(error.clone()), "offline");
        assert_eq!(error_text(error), r#"{"message":"offline"}"#);
        assert_eq!(error_text(HostError::Thrown(Value::Null)), "Host error");
        assert_eq!(error_text(HostError::Thrown(json!("offline"))), "offline");
    }
}
