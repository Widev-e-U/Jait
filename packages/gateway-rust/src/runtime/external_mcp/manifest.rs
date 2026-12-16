//! Preserve the complete MCP input schema. The subset understood by Jait's
//! tool UI is not enough to compute the operator's approved digest.
use crate::{
    contracts::bounded_json::JsonGraph,
    tools::mcp_bridge::{build_jait_description, build_jait_tool_name},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Builder {
    rows: Vec<Value>,
    names: HashSet<String>,
    bytes: usize,
}

pub(super) struct Manifest {
    pub rows: Vec<Value>,
    pub digest: String,
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !matches!(id.to_ascii_lowercase().as_str(), "jait" | "jait_core")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn sort_object(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(sort_object),
        Value::Object(object) => {
            let mut fields = std::mem::take(object).into_iter().collect::<Vec<_>>();
            fields.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
            object.extend(fields);
            object.values_mut().for_each(sort_object);
        }
        _ => {}
    }
}

impl Builder {
    pub(super) fn add(&mut self, tool: rmcp::model::Tool) -> Option<()> {
        let name = tool.name.as_ref();
        if self.rows.len() >= 1000
            || name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || !self.names.insert(name.to_owned())
        {
            return None;
        }
        let schema = tool.input_schema.as_ref();
        if schema.get("type")?.as_str()? != "object"
            || schema.get("properties").is_some_and(|p| !p.is_object())
        {
            return None;
        }
        let row = json!({"name":name,"description":tool.description.as_deref().unwrap_or_default(),"inputSchema":schema});
        self.bytes = self.bytes.checked_add(row.to_string().len())?;
        if self.bytes > 1024 * 1024 {
            return None;
        }
        self.rows.push(row);
        Some(())
    }
    pub(super) fn finish(self) -> Option<Manifest> {
        let mut canonical = self.rows.clone();
        canonical.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        let mut value = Value::Array(canonical);
        sort_object(&mut value);
        let encoded = JsonGraph::from_value(&value).stringify()?;
        // Never allow number rounding to merge distinct schemas.
        if serde_json::from_str::<Value>(&encoded).ok()? != value {
            return None;
        }
        Some(Manifest {
            rows: self.rows,
            digest: hex::encode(Sha256::digest(encoded)),
        })
    }
}

pub(super) fn definition(id: &str, row: &Value) -> Value {
    let name = row["name"].as_str().unwrap_or_default();
    let description = row["description"].as_str().unwrap_or_default();
    // MCP permits an object without a properties member. Jait's validator
    // needs a property map. Preserve the original schema in the review digest.
    let mut parameters = row["inputSchema"].clone();
    if parameters.get("properties").is_none() {
        parameters["properties"] = json!({});
    }
    json!({
        "name":build_jait_tool_name(id,name),"description":build_jait_description(id,description),
        "parameters":parameters,"tier":"external","category":"external","source":"mcp",
        "risk":"high","defaultConsentLevel":"dangerous",
        "sourceMetadata":{"kind":"mcp","serverId":id,"serverName":id},
        "discovery":{"aliases":[name,id],"capabilities":[description]}
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ping() -> rmcp::model::Tool {
        serde_json::from_value(
            json!({"name":"ping","description":"Ping","inputSchema":{"type":"object"}}),
        )
        .unwrap()
    }
    #[test]
    fn exact_node_digest_covers_schema_extensions_and_blocks_duplicates() {
        let mut builder = Builder::default();
        builder.add(ping()).unwrap();
        assert!(builder.add(ping()).is_none());
        let echo=serde_json::from_value(json!({"name":"echo","description":"Echo","inputSchema":{"properties":{"word":{"minLength":1,"type":"string"}},"required":["word"],"type":"object","additionalProperties":false}})).unwrap();
        builder.add(echo).unwrap();
        let manifest = builder.finish().unwrap();
        let ping = definition("sample", &manifest.rows[0]);
        assert_eq!(ping["parameters"]["properties"], json!({}));
        assert!(manifest.rows[0]["inputSchema"].get("properties").is_none());
        assert_eq!(
            manifest.digest,
            "848df25f4bb741480238e8b7383565cdc65a8ae1ef3d42e970c6c0b904aec862"
        );
        assert_eq!(
            definition("sample", &manifest.rows[1])["parameters"]["additionalProperties"],
            false
        );
        for id in ["", "jait", "JAIT_CORE", "a.b", "../s"] {
            assert!(!valid_id(id));
        }
    }
}
