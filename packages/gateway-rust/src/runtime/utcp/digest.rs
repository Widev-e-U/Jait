//! Descriptor comparison only. Host locale can change TypeScript ordering.
use icu_collator::{Collator, CollatorBorrowed, options::CollatorOptions};
use serde_json::Value;
use sha2::{Digest, Sha256};

// JSON.stringify enumerates canonical array indices before other object keys.
fn index(key: &str) -> u32 {
    match key.parse::<u32>() {
        Ok(n) if n.to_string() == key => n,
        _ => u32::MAX,
    }
}

fn encode(value: &Value, order: &CollatorBorrowed<'_>, out: &mut String) -> Option<()> {
    match value {
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                encode(item, order, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|(a, _), (b, _)| {
                index(a).cmp(&index(b)).then_with(|| order.compare(a, b))
            });
            out.push('{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).ok()?);
                out.push(':');
                encode(item, order, out)?;
            }
            out.push('}');
        }
        Value::Number(n) => out.push_str(ryu_js::Buffer::new().format(n.as_f64()?)),
        _ => out.push_str(&value.to_string()),
    }
    Some(())
}

pub(super) fn digest(tools: &[Value]) -> Option<String> {
    let order = Collator::try_new(Default::default(), CollatorOptions::default()).ok()?;
    let mut sorted = tools.to_vec();
    if sorted.iter().any(|t| !t["name"].is_string()) {
        return None;
    }
    sorted.sort_by(|a, b| order.compare(a["name"].as_str().unwrap(), b["name"].as_str().unwrap()));
    let mut text = String::new();
    encode(&Value::Array(sorted), &order, &mut text)?;
    Some(format!("{:x}", Sha256::digest(text.as_bytes())))
}

#[test]
fn utcp_digest_matches_typescript() {
    let rows: Vec<Value> =
        serde_json::from_str(include_str!("../../../tests/fixtures/utcp-digests.json")).unwrap();
    assert_ne!(rows[0]["digest"], rows[1]["digest"]);
    for row in rows {
        let mut tools = row["tools"].as_array().unwrap().clone();
        assert_eq!(digest(&tools).unwrap(), row["digest"].as_str().unwrap());
        tools.reverse();
        assert_eq!(digest(&tools).unwrap(), row["digest"].as_str().unwrap());
    }
    assert!(digest(&[serde_json::json!({"name":false})]).is_none());
}
