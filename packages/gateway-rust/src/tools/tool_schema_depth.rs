//! Restrict only the schema sent to the provider. Execution keeps the original schema.
use serde_json::{Value, json};

const MAX_TOOL_SCHEMA_DEPTH: usize = 8;

pub(crate) fn prune(schema: &Value) -> Value {
    prune_at_depth(schema, 0)
}

fn prune_at_depth(schema: &Value, depth: usize) -> Value {
    match schema {
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| prune_at_depth(value, depth + 1))
                .collect(),
        ),
        Value::Object(fields) if depth > MAX_TOOL_SCHEMA_DEPTH => {
            match fields.get("description").and_then(Value::as_str) {
                Some(description) => json!({"description": description}),
                None => json!({}),
            }
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                // The reference builds a plain JS object. __proto__ is not an own key of its result.
                .filter(|(key, _)| key.as_str() != "__proto__")
                .map(|(key, value)| (key.clone(), prune_at_depth(value, depth + 1)))
                .collect(),
        ),
        scalar => scalar.clone(),
    }
}
