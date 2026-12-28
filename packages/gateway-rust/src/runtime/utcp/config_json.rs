//! Decode a saved manual without silently replacing earlier ownership or approval fields.
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

pub(super) fn parse(bytes: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice::<UniqueValue>(bytes).map(|value| value.0)
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        decoder.deserialize_any(ConfigVisitor).map(Self)
    }
}

struct ConfigVisitor;

impl<'de> Visitor<'de> for ConfigVisitor {
    type Value = Value;

    fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("JSON with unique object keys")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = input.next_key::<String>()? {
            // Escaped and unescaped spellings refer to the same decoded key.
            if fields.contains_key(&key) {
                return Err(A::Error::custom("duplicate UTCP configuration key"));
            }
            fields.insert(key, input.next_value::<UniqueValue>()?.0);
        }
        Ok(Value::Object(fields))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = input.next_element::<UniqueValue>()? {
            items.push(item.0);
        }
        Ok(Value::Array(items))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_fields_at_each_depth() {
        for input in [
            r#"{"manuals":[],"manuals":[]}"#,
            r#"{"manuals":[{"ownerId":"a","owner\u0049d":"b"}]}"#,
            r#"{"manuals":[{"approvedToolDigest":null,"approvedToolDigest":"ok"}]}"#,
            r#"{"manuals":[{"callTemplate":{"url":"a","url":"b"}}]}"#,
        ] {
            assert!(
                parse(input.as_bytes())
                    .unwrap_err()
                    .to_string()
                    .contains("duplicate UTCP configuration key")
            );
        }
    }

    #[test]
    fn preserves_separate_objects_and_json_semantics() {
        let raw = br#"{"manuals":[{"ownerId":"a"},{"ownerId":"b"}],"extra":[null,true,-1,18446744073709551615,1.25,{}]}"#;
        let expected: Value = serde_json::from_slice(raw).unwrap();
        assert_eq!(parse(raw).unwrap().to_string(), expected.to_string());
        assert!(parse(b"{}{}").is_err());
        assert!(parse(b"[1e400]").is_err());
        assert!(parse(format!("{}{}", "[".repeat(130), "]".repeat(130)).as_bytes()).is_err());
    }
}
