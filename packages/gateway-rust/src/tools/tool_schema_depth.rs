//! Restrict only the schema sent to the provider. Execution keeps the original schema.
use serde_json::{Value, json};

const MAX_TOOL_SCHEMA_DEPTH: usize = 8;

pub(crate) fn prune(schema: &Value) -> Value {
    if needs_pruning(schema, 0) {
        prune_at_depth(schema, 0)
    } else {
        schema.clone()
    }
}

fn needs_pruning(schema: &Value, depth: usize) -> bool {
    match schema {
        Value::Array(values) if depth > MAX_TOOL_SCHEMA_DEPTH => values
            .iter()
            .any(|value| value.is_array() || value.is_object()),
        Value::Array(values) => values.iter().any(|value| needs_pruning(value, depth + 1)),
        Value::Object(fields) => {
            depth > MAX_TOOL_SCHEMA_DEPTH
                || fields.contains_key("__proto__")
                || fields.values().any(|value| needs_pruning(value, depth + 1))
        }
        _ => false,
    }
}

fn prune_at_depth(schema: &Value, depth: usize) -> Value {
    match schema {
        // Keep scalar enum, required and type values past the boundary.
        // Stop at the next nested array to bound work even on hostile schemas.
        Value::Array(values) if depth > MAX_TOOL_SCHEMA_DEPTH => Value::Array(
            values
                .iter()
                .map(|value| match value {
                    Value::Array(_) => Value::Array(Vec::new()),
                    Value::Object(_) => prune_at_depth(value, depth + 1),
                    scalar => scalar.clone(),
                })
                .collect(),
        ),
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| prune_at_depth(value, depth + 1))
                .collect(),
        ),
        Value::Object(fields) if depth > MAX_TOOL_SCHEMA_DEPTH => {
            let mut collapsed = json!({});
            if let Some(kind) = fields.get("type")
                && (kind.is_string()
                    || kind
                        .as_array()
                        .is_some_and(|items| items.iter().all(Value::is_string)))
            {
                collapsed["type"] = kind.clone();
            }
            if let Some(description) = fields.get("description").filter(|v| v.is_string()) {
                collapsed["description"] = description.clone();
            }
            collapsed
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_types_and_array_leaves_survive_only_where_node_preserves_them() {
        let leaves = json!([0,"foo",null,true,[[{"hidden":true}]],
        {"type":["string","null"],"description":"ok","pattern":"secret"},
        {"type":"array","description":0,"items":{"type":"number"}},
        {"type":["object",null],"description":"kept"},
        {"type":{"type":"invalid"},"description":false}]);
        let expected = json!([0,"foo",null,true,[],{"type":["string","null"],"description":"ok"},
        {"type":"array"},{"description":"kept"},{}]);
        let mut schema = leaves.clone();
        for _ in 0..=MAX_TOOL_SCHEMA_DEPTH {
            schema = json!({"field":schema});
        }
        let original = schema.clone();
        let mut visible = prune(&schema);
        for _ in 0..=MAX_TOOL_SCHEMA_DEPTH {
            visible = visible["field"].take();
        }
        assert_eq!(visible, expected);
        assert_eq!(schema, original);
    }

    #[test]
    fn cap_is_inclusive_and_never_treats_a_scalar_as_a_schema() {
        let definition = json!({"type":"string","description":"value","enum":["a","b"]});
        assert_eq!(
            prune_at_depth(&definition, MAX_TOOL_SCHEMA_DEPTH),
            definition
        );
        assert_eq!(
            prune_at_depth(&definition, MAX_TOOL_SCHEMA_DEPTH + 1),
            json!({"type":"string","description":"value"})
        );
        assert_eq!(prune_at_depth(&json!(42), MAX_TOOL_SCHEMA_DEPTH + 10), 42);
    }
}
