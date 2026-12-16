//! Match JavaScript string limits, including paired UTF-16 code units.
use serde_json::Value;

pub(crate) fn lengths_match(raw: &Value, value: &Value) -> bool {
    match value {
        Value::String(s) => {
            let len = s.encode_utf16().count() as u64;
            raw["minLength"].as_u64().is_none_or(|min| len >= min)
                && raw["maxLength"].as_u64().is_none_or(|max| len <= max)
        }
        Value::Array(values) => raw
            .get("items")
            .is_none_or(|rule| values.iter().all(|v| lengths_match(rule, v))),
        Value::Object(object) => raw["properties"].as_object().is_none_or(|fields| {
            object
                .iter()
                .all(|(name, v)| fields.get(name).is_none_or(|rule| lengths_match(rule, v)))
        }),
        _ => true,
    }
}
