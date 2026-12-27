//! Narrow review-only conversion for the parameterless OpenAPI 3 GET fixture.
use super::{digest, plain_template};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    openapi: String,
    info: Info,
    servers: [Server; 1],
    paths: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Info {
    title: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Path {
    get: Operation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Operation {
    operation_id: String,
    description: String,
    parameters: Vec<Value>,
    responses: Value,
}

fn identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub(super) fn convert(body: &[u8], id: &str) -> Option<Vec<Value>> {
    let doc: Document = serde_json::from_slice(body).ok()?;
    let title = doc.info.title.replace(' ', "_");
    let paths = doc.paths.as_object()?;
    if doc.openapi != "3.0.0"
        || doc.info.version.is_empty()
        || !identifier(&title)
        || !identifier(id)
        || paths.len() != 1
    {
        return None;
    }
    let (path, entry) = paths.iter().next()?;
    let Path { get } = Path::deserialize(entry).ok()?;
    let response = get.responses["200"]["description"].as_str()?;
    if !identifier(path.strip_prefix('/')?)
        || !identifier(&get.operation_id)
        || !get.parameters.is_empty()
        || get.responses != json!({"200":{"description":response}})
    {
        return None;
    }
    let base = &doc.servers[0].url;
    let origin = url::Url::parse(base).ok()?;
    if origin.scheme() != "https" || origin.origin().ascii_serialization() != *base {
        return None;
    }
    let mut template = json!({"name":title,"call_template_type":"http","http_method":"GET",
        "url":format!("{base}{path}")});
    if !plain_template(&template, false) {
        return None;
    }
    // The converter adds these constants. Never accept them from the document.
    template["content_type"] = json!("application/json");
    template["timeout"] = json!(30);
    let tool = json!({"name":format!("{id}.{}",get.operation_id),"description":get.description,
        "inputs":{"type":"object","properties":{}},"outputs":{},"tags":[],
        "tool_call_template":template});
    Some(vec![tool])
}

#[test]
fn utcp_intake_openapi_get() {
    use super::{Discovery, Review};
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-openapi.json")).unwrap();
    let config = json!({"id":"fixture","ownerId":"owner","vaultVariables":{},
        "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/manual"},
        "approvedToolDigest":fixture["digest"]});
    let mut slot = Discovery::new(&config).unwrap();
    let mut check = |doc: &Value| {
        let attempt = slot.begin("owner").unwrap();
        slot.finish(attempt, doc.to_string().as_bytes())
    };
    let doc = &fixture["document"];
    assert_eq!(check(doc), Review::DigestMatches);
    let mut changed = doc.clone();
    changed["paths"]["/ping"]["get"]["description"] = json!("Updated service");
    assert_eq!(check(&changed), Review::NeedsReview);
    assert_eq!(
        convert(changed.to_string().as_bytes(), "fixture")
            .and_then(|tools| digest(&tools))
            .as_deref(),
        Some("19f2aa8af7cf022e1d50231ef3a3516d5d9d34d81670587986fe45dc03bfa9b1")
    );
    for key in ["security", "components", "tools", "headers"] {
        let mut bad = doc.clone();
        bad[key] = json!([]);
        assert_eq!(check(&bad), Review::Invalid);
    }
    for url in [
        "https://127.0.0.1",
        "http://example.org",
        "https://user@example.org",
        "https://example.org/?x=1",
    ] {
        let mut bad = doc.clone();
        bad["servers"][0]["url"] = json!(url);
        assert_eq!(check(&bad), Review::Invalid);
    }
    for key in ["security", "parameters", "requestBody", "summary"] {
        let mut bad = doc.clone();
        bad["paths"]["/ping"]["get"][key] = json!([{}]);
        assert_eq!(check(&bad), Review::Invalid);
    }
}
