//! JSON-compatible storage ceilings, including JavaScript graph/UTF-16 semantics.
use serde_json::Value;
use std::collections::HashSet;
pub const SUFFIX: &str = "… [truncated by Jait]";
#[derive(Clone, Debug)]
pub enum JsonNode {
    Null,
    Bool(bool),
    Number(f64),
    String(Vec<u16>),
    BigInt(String),
    Undefined,
    Array(Vec<usize>),
    Object(Vec<(String, usize)>),
}
/// Explicit node identities represent repeated objects and cycles without unsafe code.
#[derive(Clone, Debug)]
pub struct JsonGraph {
    pub nodes: Vec<JsonNode>,
    pub root: usize,
}
impl JsonGraph {
    pub fn from_value(value: &Value) -> Self {
        fn add(value: &Value, nodes: &mut Vec<JsonNode>) -> usize {
            let node = match value {
                Value::Null => JsonNode::Null,
                Value::Bool(v) => JsonNode::Bool(*v),
                Value::Number(v) => JsonNode::Number(v.as_f64().unwrap_or(f64::NAN)),
                Value::String(v) => JsonNode::String(v.encode_utf16().collect()),
                Value::Array(v) => JsonNode::Array(v.iter().map(|v| add(v, nodes)).collect()),
                Value::Object(v) => {
                    JsonNode::Object(v.iter().map(|(k, v)| (k.clone(), add(v, nodes))).collect())
                }
            };
            let index = nodes.len();
            nodes.push(node);
            index
        }
        let mut nodes = vec![];
        let root = add(value, &mut nodes);
        Self { nodes, root }
    }
    pub fn stringify(&self) -> Option<String> {
        encode(self, self.root, &mut HashSet::new(), 0).map(|v| v.unwrap_or_else(|| "null".into()))
    }
    pub fn bounded(&self, max_bytes: usize) -> String {
        let ceiling = max_bytes.max(128);
        let original = self.stringify();
        if let Some(original) = original.as_ref().filter(|v| v.len() <= ceiling) {
            return original.clone();
        }
        for limits in [(8, 16000, 100, 100), (5, 2000, 25, 50), (3, 256, 10, 20)] {
            let mut output = Self {
                nodes: vec![],
                root: 0,
            };
            output.root = compact(self, self.root, &mut output, limits, 0, &mut HashSet::new());
            if let Some(value) = output.stringify().filter(|v| v.len() <= ceiling) {
                return value;
            }
        }
        match original {
            Some(original) => format!(
                "{{\"__jait_truncated__\":true,\"originalBytes\":{}}}",
                original.len()
            ),
            None => "{\"__jait_truncated__\":true,\"reason\":\"unserializable\"}".into(),
        }
    }
}
/// A validated JSON value retained as its original encoding. Unlike `Value`,
/// this preserves escaped lone UTF-16 surrogates in strings and object keys.
/// Callers must still bound the enclosing event and transport buffers.
#[derive(Clone, Debug)]
pub struct LosslessJsonValue(Box<serde_json::value::RawValue>);

impl LosslessJsonValue {
    /// Limits include surrounding whitespace; depth counts nested arrays and
    /// objects, with scalar values at depth zero. Invalid JSON fails closed.
    pub fn parse(raw: &str, max_bytes: usize, max_depth: usize) -> Result<Self, &'static str> {
        if raw.len() > max_bytes {
            return Err("JSON value exceeds byte limit");
        }
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        for byte in raw.bytes() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    in_string = false;
                }
            } else {
                match byte {
                    b'"' => in_string = true,
                    b'[' | b'{' => {
                        depth = depth.checked_add(1).ok_or("JSON nesting exceeds limit")?;
                        if depth > max_depth {
                            return Err("JSON nesting exceeds limit");
                        }
                    }
                    b']' | b'}' => depth = depth.checked_sub(1).ok_or("invalid JSON value")?,
                    _ => {}
                }
            }
        }
        let parsed: &serde_json::value::RawValue =
            serde_json::from_str(raw).map_err(|_| "invalid JSON value")?;
        let value = serde_json::value::RawValue::from_string(parsed.get().to_owned())
            .map_err(|_| "invalid JSON value")?;
        Ok(Self(value))
    }

    pub fn as_json(&self) -> &str {
        self.0.get()
    }

    /// JavaScript truthiness of a JSON value, independent of its original bytes.
    pub fn is_truthy(&self) -> bool {
        match self.as_json().as_bytes()[0] {
            b'n' | b'f' => false,
            b't' | b'[' | b'{' => true,
            b'"' => self.as_json() != "\"\"",
            _ => self
                .as_json()
                .parse::<f64>()
                .is_ok_and(|n| n != 0.0 && !n.is_nan()),
        }
    }
}

impl serde::Serialize for LosslessJsonValue {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// JavaScript text can contain lone UTF-16 surrogates after slicing. Keep the
/// code units until a transport encodes them instead of silently substituting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Utf16Text(pub Vec<u16>);
impl Utf16Text {
    /// Decode a JSON string literal without discarding unpaired UTF-16 units.
    /// The limit is in code units and is checked before each append.
    pub fn from_json_literal(raw: &str, max_units: usize) -> Result<Self, &'static str> {
        // Every JSON-encoded UTF-16 unit takes at most six bytes (\uXXXX).
        if raw.len() > max_units.saturating_mul(6).saturating_add(2) {
            return Err("JSON string exceeds UTF-16 limit");
        }
        let raw_value = serde_json::value::RawValue::from_string(raw.to_owned())
            .map_err(|_| "invalid JSON string")?;
        let literal = raw_value.get();
        if !literal.starts_with('"') || !literal.ends_with('"') {
            return Err("expected JSON string");
        }
        let mut chars = literal[1..literal.len() - 1].chars();
        let mut units = Vec::new();
        while let Some(ch) = chars.next() {
            let mut encoded = [0u16; 2];
            let chunk: &[u16] = if ch == '\\' {
                match chars.next().ok_or("invalid JSON escape")? {
                    'u' => {
                        let mut unit = 0u16;
                        for _ in 0..4 {
                            unit = unit * 16
                                + chars
                                    .next()
                                    .and_then(|c| c.to_digit(16))
                                    .ok_or("invalid JSON escape")?
                                    as u16;
                        }
                        encoded[0] = unit;
                        &encoded[..1]
                    }
                    escape => {
                        let c = match escape {
                            '"' => '"',
                            '\\' => '\\',
                            '/' => '/',
                            'b' => '\u{0008}',
                            'f' => '\u{000c}',
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            _ => return Err("invalid JSON escape"),
                        };
                        c.encode_utf16(&mut encoded)
                    }
                }
            } else {
                ch.encode_utf16(&mut encoded)
            };
            if chunk.len() > max_units.saturating_sub(units.len()) {
                return Err("JSON string exceeds UTF-16 limit");
            }
            units.extend_from_slice(chunk);
        }
        Ok(Self(units))
    }
}
impl From<&str> for Utf16Text {
    fn from(value: &str) -> Self {
        Self(value.encode_utf16().collect())
    }
}
impl From<String> for Utf16Text {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}
impl<'de> serde::Deserialize<'de> for Utf16Text {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <String as serde::Deserialize>::deserialize(deserializer).map(Self::from)
    }
}
impl serde::Serialize for Utf16Text {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let raw = serde_json::value::RawValue::from_string(quote(&self.0)).expect("quoted UTF-16");
        serde::Serialize::serialize(&raw, serializer)
    }
}
fn quote(units: &[u16]) -> String {
    if let Ok(text) = String::from_utf16(units) {
        return quote_str(&text);
    }

    // Rust strings cannot contain lone surrogates. Escape those code units
    // individually so they survive a JavaScript round trip.
    let mut result = String::from("\"");
    for ch in char::decode_utf16(units.iter().copied()) {
        match ch {
            Ok(ch) => {
                let text = serde_json::to_string(&ch.to_string()).expect("JSON character");
                result.push_str(&text[1..text.len() - 1]);
            }
            Err(e) => result.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    result.push('"');
    result
}
fn quote_str(text: &str) -> String {
    serde_json::to_string(text).expect("JSON string")
}
fn number(value: f64) -> String {
    number_text(value, &mut ryu_js::Buffer::new()).to_owned()
}

fn number_text(value: f64, buffer: &mut ryu_js::Buffer) -> &str {
    if value.is_finite() {
        buffer.format(value)
    } else {
        "null"
    }
}

/// Count UTF-16 code units in the same JSON that `JsonGraph::from_value`
/// serializes. A `Value` is a tree, and member order does not affect length.
pub(crate) fn json_utf16_len(value: &Value) -> usize {
    fn count(value: &Value, depth: usize) -> Option<usize> {
        // Match the graph serializer's depth limit and serde fallback.
        if depth > 512 {
            return None;
        }
        Some(match value {
            Value::Null | Value::Bool(true) => 4,
            Value::Bool(false) => 5,
            Value::Number(value) => number_text(
                value.as_f64().unwrap_or(f64::NAN),
                &mut ryu_js::Buffer::new(),
            )
            .len(),
            Value::String(value) => quoted_utf16_len(value),
            Value::Array(values) => values
                .iter()
                .try_fold(2 + values.len().saturating_sub(1), |len, value| {
                    Some(len + count(value, depth + 1)?)
                })?,
            Value::Object(entries) => entries.iter().try_fold(
                2 + entries.len().saturating_sub(1),
                |len, (key, value)| {
                    Some(len + quoted_utf16_len(key) + 1 + count(value, depth + 1)?)
                },
            )?,
        })
    }
    count(value, 0).unwrap_or_else(|| value.to_string().encode_utf16().count())
}

fn quoted_utf16_len(text: &str) -> usize {
    // Width in the emitted JSON string for each UTF-8 byte. Continuation
    // bytes are represented by their lead byte, and four-byte scalars count
    // as two UTF-16 units. JSON control-character escapes are six units unless
    // they have a two-character spelling.
    const WIDTHS: [u8; 256] = {
        let mut widths = [1; 256];
        let mut i = 0;
        while i < 32 {
            widths[i] = 6;
            i += 1;
        }
        i = 128;
        while i < 192 {
            widths[i] = 0;
            i += 1;
        }
        i = 240;
        while i < 256 {
            widths[i] = 2;
            i += 1;
        }
        let escapes = b"\"\\\x08\t\n\x0c\r";
        let mut i = 0;
        while i < escapes.len() {
            widths[escapes[i] as usize] = 2;
            i += 1;
        }
        widths
    };
    2 + text
        .bytes()
        .map(|byte| usize::from(WIDTHS[byte as usize]))
        .sum::<usize>()
}

fn ordered(entries: &[(String, usize)]) -> Vec<&(String, usize)> {
    let index = |key: &str| {
        key.parse::<u32>()
            .ok()
            .filter(|n| *n < u32::MAX && n.to_string() == key)
    };
    let mut indices = entries
        .iter()
        .filter(|(k, _)| index(k).is_some())
        .collect::<Vec<_>>();
    indices.sort_by_key(|(k, _)| index(k).unwrap());
    indices.extend(entries.iter().filter(|(k, _)| index(k).is_none()));
    indices
}
/// Outer option is failure (cycle/BigInt); inner option is JavaScript undefined.
fn encode(
    graph: &JsonGraph,
    id: usize,
    active: &mut HashSet<usize>,
    depth: usize,
) -> Option<Option<String>> {
    if depth > 512 {
        return None;
    }
    let node = graph.nodes.get(id)?;
    Some(Some(match node {
        JsonNode::Null => "null".into(),
        JsonNode::Bool(v) => v.to_string(),
        JsonNode::Number(v) => number(*v),
        JsonNode::String(v) => quote(v),
        JsonNode::Undefined => return Some(None),
        JsonNode::BigInt(_) => return None,
        JsonNode::Array(values) => {
            if !active.insert(id) {
                return None;
            }
            let mut elements = vec![];
            for &child in values {
                elements
                    .push(encode(graph, child, active, depth + 1)?.unwrap_or_else(|| "null".into()))
            }
            active.remove(&id);
            format!("[{}]", elements.join(","))
        }
        JsonNode::Object(values) => {
            if !active.insert(id) {
                return None;
            }
            let mut elements = vec![];
            for (key, child) in ordered(values) {
                if let Some(value) = encode(graph, *child, active, depth + 1)? {
                    elements.push(format!("{}:{value}", quote_str(key)))
                }
            }
            active.remove(&id);
            format!("{{{}}}", elements.join(","))
        }
    }))
}
fn truncate(units: &[u16], max: usize) -> Vec<u16> {
    if units.len() <= max {
        return units.to_vec();
    }
    let suffix = SUFFIX.encode_utf16().collect::<Vec<_>>();
    let mut end = max.saturating_sub(suffix.len()).min(units.len());
    if end > 0
        && end < units.len()
        && (0xd800..=0xdbff).contains(&units[end - 1])
        && (0xdc00..=0xdfff).contains(&units[end])
    {
        end -= 1
    }
    let mut value = units[..end].to_vec();
    value.extend(suffix);
    value
}
fn push(graph: &mut JsonGraph, node: JsonNode) -> usize {
    let id = graph.nodes.len();
    graph.nodes.push(node);
    id
}
fn text(graph: &mut JsonGraph, value: &str) -> usize {
    push(graph, JsonNode::String(value.encode_utf16().collect()))
}
fn compact(
    input: &JsonGraph,
    id: usize,
    output: &mut JsonGraph,
    limits: (usize, usize, usize, usize),
    depth: usize,
    seen: &mut HashSet<usize>,
) -> usize {
    let Some(node) = input.nodes.get(id) else {
        return push(output, JsonNode::Undefined);
    };
    let compacted = match node {
        JsonNode::Null | JsonNode::Bool(_) | JsonNode::Number(_) | JsonNode::Undefined => {
            node.clone()
        }
        JsonNode::String(v) => JsonNode::String(truncate(v, limits.1)),
        JsonNode::BigInt(v) => JsonNode::String(v.encode_utf16().collect()),
        JsonNode::Array(values) => {
            if depth >= limits.0 {
                return text(output, "[nested value truncated]");
            }
            if !seen.insert(id) {
                return text(output, "[circular reference]");
            }
            let mut result = values
                .iter()
                .take(limits.2)
                .map(|v| compact(input, *v, output, limits, depth + 1, seen))
                .collect::<Vec<_>>();
            if values.len() > limits.2 {
                result.push(text(
                    output,
                    &format!("[{} more item(s) truncated]", values.len() - limits.2),
                ))
            }
            JsonNode::Array(result)
        }
        JsonNode::Object(values) => {
            if depth >= limits.0 {
                return text(output, "[nested value truncated]");
            }
            if !seen.insert(id) {
                return text(output, "[circular reference]");
            }
            let mut result = vec![];
            for (key, child) in ordered(values).into_iter().take(limits.3) {
                let child = compact(input, *child, output, limits, depth + 1, seen);
                if key != "__proto__" && !matches!(output.nodes[child], JsonNode::Undefined) {
                    result.push((key.clone(), child))
                }
            }
            if values.len() > limits.3 {
                let id = push(output, JsonNode::Number((values.len() - limits.3) as f64));
                if let Some((_, value)) = result
                    .iter_mut()
                    .find(|(k, _)| k == "__jait_truncated_entries__")
                {
                    *value = id
                } else {
                    result.push(("__jait_truncated_entries__".into(), id))
                }
            }
            JsonNode::Object(result)
        }
    };
    push(output, compacted)
}
pub fn serialize_bounded_json(value: &Value, max_bytes: usize) -> String {
    JsonGraph::from_value(value).bounded(max_bytes)
}
pub fn limit_utf8(value: &str, max_bytes: usize, suffix: Option<&str>) -> String {
    if value.len() <= max_bytes {
        return value.into();
    }
    let suffix = suffix.unwrap_or(SUFFIX);
    let suffix = if suffix.len() <= max_bytes {
        suffix
    } else {
        ""
    };
    let mut end = (max_bytes - suffix.len()).min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1
    }
    format!("{}{suffix}", &value[..end])
}
pub fn limit_serialized_json(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.into();
    }
    match serde_json::from_str::<Value>(value) {
        Ok(value) => serialize_bounded_json(&value, max_bytes),
        Err(_) => serialize_bounded_json(
            &serde_json::json!({"__jait_truncated__":true,"reason":"invalid JSON","preview":value}),
            max_bytes,
        ),
    }
}

/// Enumerable JSON object fields, including JavaScript string-index UTF-16 units.
pub fn object_spread(
    value: &Value,
) -> std::collections::BTreeMap<String, Box<serde_json::value::RawValue>> {
    use serde_json::value::{RawValue, to_raw_value};
    match value {
        Value::Object(fields) => fields
            .iter()
            .map(|(k, v)| (k.clone(), to_raw_value(v).expect("JSON value")))
            .collect(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), to_raw_value(v).expect("JSON value")))
            .collect(),
        Value::String(text) => text
            .encode_utf16()
            .enumerate()
            .map(|(i, unit)| {
                (
                    i.to_string(),
                    RawValue::from_string(
                        serde_json::to_string(&Utf16Text(vec![unit])).expect("UTF-16 JSON"),
                    )
                    .expect("JSON string"),
                )
            })
            .collect(),
        _ => Default::default(),
    }
}

#[cfg(test)]
mod utf16_literal_tests {
    use super::{JsonGraph, Utf16Text};

    #[test]
    fn quotes_unicode_keys_and_values_with_json_escaping() {
        let text = "ä😀\u{2028}\u{0001}\n\"\\";
        let value = serde_json::json!({(text): text});
        let expected = "{\"ä😀\u{2028}\\u0001\\n\\\"\\\\\":\"ä😀\u{2028}\\u0001\\n\\\"\\\\\"}";
        assert_eq!(
            JsonGraph::from_value(&value).stringify().as_deref(),
            Some(expected)
        );
    }

    #[test]
    fn json_length_matches_serialization_in_utf16() {
        let escaped: String = (0..=31).map(char::from).collect();
        let values = [
            serde_json::json!({"2": 1e-7, "1": 1e21, "keys": {(&escaped): "ä😀\u{2028}\"\\/"}}),
            serde_json::json!([9007199254740993_u64, -0.0, null, true, false, [], {}]),
            (0..513).fold(serde_json::json!(9007199254740993_u64), |value, _| {
                serde_json::Value::Array(vec![value])
            }),
        ];
        for value in values {
            let serialized = JsonGraph::from_value(&value)
                .stringify()
                .unwrap_or_else(|| value.to_string());
            assert_eq!(
                super::json_utf16_len(&value),
                serialized.encode_utf16().count()
            );
        }
    }

    #[test]
    fn bounded_literal_roundtrip_preserves_code_units() {
        let original = Utf16Text(vec![0xd800, 0x61, 0xdc00, 0xd83d, 0xde00, 0x0a]);
        let json = serde_json::to_string(&original).unwrap();
        assert_eq!(Utf16Text::from_json_literal(&json, 6).unwrap(), original);
        assert!(Utf16Text::from_json_literal(&json, 5).is_err());
        assert_eq!(
            Utf16Text::from_json_literal(r#""\uD83D\uDE00\/\t""#, 4)
                .unwrap()
                .0,
            vec![0xd83d, 0xde00, 0x2f, 0x09]
        );
        for invalid in [r#""\uD80G""#, r#""\x""#, "null", "\"unterminated"] {
            assert!(Utf16Text::from_json_literal(invalid, 100).is_err());
        }
    }
}

#[cfg(test)]
mod lossless_value_tests {
    use super::LosslessJsonValue;

    #[test]
    fn bounded_values_preserve_raw_json_and_js_truthiness() {
        for (raw, truthy) in [
            ("null", false),
            ("false", false),
            ("true", true),
            ("0", false),
            ("-0.0", false),
            ("1e-400", false),
            ("1e400", true),
            ("\"\"", false),
            (r#""\u0000""#, true),
            ("[]", true),
            (r#"{"\ud800":["\udc00",false]}"#, true),
        ] {
            let value = LosslessJsonValue::parse(raw, 100, 2)
                .unwrap_or_else(|error| panic!("{raw}: {error}"));
            assert_eq!(value.as_json(), raw);
            assert_eq!(serde_json::to_string(&value).unwrap(), raw);
            assert_eq!(value.is_truthy(), truthy, "{raw}");
        }
    }

    #[test]
    fn bounded_values_reject_invalid_or_oversized_inputs() {
        assert!(LosslessJsonValue::parse(" [1] ", 4, 1).is_err());
        assert!(LosslessJsonValue::parse("[[0]]", 5, 1).is_err());
        assert!(LosslessJsonValue::parse(r#"["[{}]"]"#, 20, 1).is_ok());
        for raw in ["", "[", "01", r#""\uD80G""#, "true false"] {
            assert!(LosslessJsonValue::parse(raw, 100, 10).is_err(), "{raw}");
        }
    }
}
