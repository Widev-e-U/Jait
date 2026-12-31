//! Validate discovered definitions against saved approvals.
#[cfg(test)]
mod approval;
#[cfg(test)]
mod batch;
#[cfg(test)]
mod call;
mod loopback;
pub(super) use loopback::Target;
mod openapi;
#[cfg(test)]
mod shorthand;
#[allow(dead_code, reason = "UTCP manual writes are still unmounted")]
mod stage_add;
pub(super) mod vault;
const MAX_BYTES: usize = 2_000_000;
const MAX_TOOLS: usize = 1_000;
use super::{VaultHeader, digest::digest, plain_get, plain_template, valid_loader};
use serde_json::{Value, json};
use std::{collections::HashSet, net::SocketAddr, sync::Arc};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Review {
    Stale,
    Invalid,
    NeedsReview,
    #[cfg(test)]
    DigestMatches,
    InvalidNames,
    NameCollision(String),
}

// Validated manuals use their ID as the call template name.
fn local_name<'a>(id: &str, raw: &'a str) -> &'a str {
    raw.strip_prefix(id)
        .and_then(|suffix| suffix.strip_prefix('.'))
        .unwrap_or(raw)
}

// Check wrapper inputs only after approval. Keep the review free of registry side effects.
fn validated_local_name<'a>(id: &str, tool: &'a Value) -> Option<&'a str> {
    let local = local_name(id, tool["name"].as_str()?);
    let inputs = tool["inputs"].as_object()?;
    if local.is_empty()
        || inputs
            .get("properties")
            .is_some_and(|v| !v.is_null() && !v.is_object())
        || tool.get("description").is_some_and(|v| !v.is_string())
    {
        return None;
    }
    if !tool["tags"].is_null() && !tool["tags"].as_array()?.iter().all(Value::is_string) {
        return None;
    }
    Some(local)
}

pub(super) fn tool_definition(config: &Value, descriptor: &Value) -> Option<Value> {
    let id = config["id"].as_str()?;
    let manual = config["name"].as_str()?;
    let raw = descriptor["name"].as_str()?;
    let local = validated_local_name(id, descriptor)?;
    let mut parameters = descriptor["inputs"].clone();
    parameters["type"] = json!("object");
    if parameters["properties"].is_null() {
        parameters["properties"] = json!({});
    }
    parameters["required"] = Value::Array(
        parameters["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v.is_string())
            .cloned()
            .collect(),
    );
    let description = descriptor["description"].as_str().unwrap_or("undefined");
    let mut capabilities = vec![descriptor["description"].clone()];
    if let Some(tags) = descriptor["tags"].as_array() {
        capabilities.extend_from_slice(tags);
    }
    Some(json!({
        "name":format!("utcp.{id}.{local}"), "displayName":format!("{manual}: {raw}"),
        "description":format!("[UTCP: {manual}] {description}"), "parameters":parameters,
        "discovery":{"aliases":[raw,manual],"capabilities":capabilities},
        "source":"utcp", "tier":"external", "category":"external",
        "risk":"high", "defaultConsentLevel":"dangerous",
        "sourceMetadata":{"kind":"utcp","manualId":id,"manualName":manual,"ownerId":config["ownerId"]}
    }))
}

fn collision_message(id: &str, local: &str) -> String {
    // Limit reflected text to a registry-sized identifier.
    if id.len() + local.len() + "utcp..".len() <= 256
        && !local.is_empty()
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        format!("UTCP tool name collision: utcp.{id}.{local}")
    } else {
        "UTCP tool name collision".into()
    }
}

#[test]
fn utcp_intake_collision_message() {
    for unsafe_name in ["", "ping\nother", "ping?token=value", &"x".repeat(256)] {
        assert_eq!(
            collision_message("fixture", unsafe_name),
            "UTCP tool name collision"
        );
    }
}

pub(super) struct Attempt(Arc<()>);

// One slot per immutable manual configuration. Replace it on every config change.
pub(super) struct Discovery<'a> {
    config: &'a Value,
    current: Option<Arc<()>>,
    activation: Option<Target>,
    vault_header: Option<VaultHeader<'a>>,
}

impl<'a> Discovery<'a> {
    pub(super) fn new(config: &'a Value) -> Option<Self> {
        (valid_loader(config) && plain_get(config)).then_some(Self {
            config,
            current: None,
            activation: None,
            vault_header: None,
        })
    }

    pub(super) fn for_local_selection(config: &'a Value, socket: SocketAddr) -> Option<Self> {
        if !valid_loader(config) || !super::reviewable_manual(config) {
            return None;
        }
        let vault_header = super::vault_header(config, true);
        (plain_get(config) || vault_header.is_some()).then_some(Self {
            config,
            current: None,
            activation: Some(Target::Local(socket)),
            vault_header,
        })
    }

    pub(super) fn for_public_selection(config: &'a Value) -> Option<Self> {
        if !valid_loader(config) || !super::reviewable_manual(config) {
            return None;
        }
        let plain = plain_get(config)
            && config.get("applyApiKeyToTools").is_none_or(|v| v == false)
            && plain_template(&config["callTemplate"], false);
        let vault_header = super::vault_header(config, false);
        (plain || vault_header.is_some()).then_some(Self {
            config,
            current: None,
            activation: Some(Target::Public),
            vault_header,
        })
    }

    pub(super) fn begin(&mut self, owner: &str) -> Option<Attempt> {
        if self.config["ownerId"].as_str() != Some(owner) {
            return None;
        }
        let token = Arc::new(());
        self.current = Some(token.clone());
        Some(Attempt(token))
    }

    #[cfg(test)]
    pub(super) fn finish(&mut self, attempt: Attempt, body: &[u8]) -> Review {
        self.approved_tools(attempt, body)
            .map_or_else(|review| review, |_| Review::DigestMatches)
    }

    fn approved_tools(&mut self, attempt: Attempt, body: &[u8]) -> Result<Vec<Value>, Review> {
        if !self
            .current
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, &attempt.0))
        {
            return Err(Review::Stale);
        }
        self.current = None;
        self.review_body(body)
    }

    fn review_body(&self, body: &[u8]) -> Result<Vec<Value>, Review> {
        let source = &self.config["callTemplate"];
        let allow_loopback = !plain_template(source, false);
        let id = self.config["id"].as_str().ok_or(Review::Invalid)?;
        let header_auth = if self.vault_header.is_some() {
            Some((
                &source["auth"],
                source["url"].as_str().ok_or(Review::Invalid)?,
            ))
        } else {
            None
        };
        let tools = descriptors(body, allow_loopback, id, self.activation, header_auth)?;
        let hash = digest(&tools).ok_or(Review::Invalid)?;
        if self.config["approvedToolDigest"].as_str() != Some(hash.as_str()) {
            return Err(Review::NeedsReview);
        }
        let mut names = HashSet::new();
        for tool in &tools {
            let local = validated_local_name(id, tool).ok_or(Review::Invalid)?;
            if !names.insert(local) {
                return Err(Review::NameCollision(collision_message(id, local)));
            }
        }
        Ok(tools)
    }
}

// The TypeScript client prefixes tool names and supplies output and tag defaults
// before computing the approval digest. This subset has a fixed input schema
// and plain HTTP templates whose fields the SDK preserves.
fn normalize_plain_tool(id: &str, tool: &mut Value) -> Option<()> {
    let local = local_name(id, tool["name"].as_str()?);
    let canonical_name = format!("{id}.{local}");
    if local.is_empty()
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || canonical_name.len() > 250
    {
        return None;
    }
    let fields = tool.as_object_mut()?;
    if !fields.keys().all(|key| {
        matches!(
            key.as_str(),
            "name" | "description" | "inputs" | "outputs" | "tags" | "tool_call_template"
        )
    }) || !fields.get("description").is_some_and(Value::is_string)
        || fields.get("inputs") != Some(&json!({"type":"object","properties":{}}))
        || fields
            .get("outputs")
            .is_some_and(|outputs| outputs != &json!({}))
        || fields.get("tags").is_some_and(|tags| {
            !tags
                .as_array()
                .is_some_and(|tags| tags.iter().all(Value::is_string))
        })
    {
        return None;
    }
    let template = fields.get("tool_call_template")?.as_object()?;
    if !template.keys().all(|key| {
        matches!(
            key.as_str(),
            "name" | "call_template_type" | "http_method" | "url"
        )
    }) || template.get("http_method") != Some(&json!("GET"))
        || !template
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| !name.is_empty())
    {
        return None;
    }
    fields.insert("name".into(), json!(canonical_name));
    fields.entry("outputs").or_insert_with(|| json!({}));
    fields.entry("tags").or_insert_with(|| json!([]));
    Some(())
}

#[cfg(test)]
fn response_digest(body: &[u8], allow_loopback: bool) -> Option<String> {
    digest(&descriptors(body, allow_loopback, "", None, None).ok()?)
}

fn descriptors(
    body: &[u8],
    allow_loopback: bool,
    id: &str,
    activation: Option<Target>,
    header_auth: Option<(&Value, &str)>,
) -> Result<Vec<Value>, Review> {
    if body.len() > MAX_BYTES {
        return Err(Review::Invalid);
    }
    let mut manual: Value = serde_json::from_slice(body).map_err(|_| Review::Invalid)?;
    if manual.get("openapi").is_some() {
        let socket = match activation {
            Some(Target::Local(socket)) => Some(socket),
            _ => None,
        };
        return openapi::convert(body, id, socket, header_auth).ok_or(Review::Invalid);
    }
    let Value::Array(mut tools) = manual["tools"].take() else {
        return Err(Review::Invalid);
    };
    if !(1..=MAX_TOOLS).contains(&tools.len())
        || (header_auth.is_some() && !matches!(activation, Some(Target::Public)))
    {
        return Err(Review::Invalid);
    }
    let allow_loopback = allow_loopback && header_auth.is_none();
    let mut names = HashSet::new();
    for tool in &tools {
        let name = tool["name"].as_str().ok_or(Review::Invalid)?;
        if name.is_empty() || !names.insert(name) {
            return Err(Review::InvalidNames);
        }
        if !tool["inputs"].is_object()
            || !plain_template(&tool["tool_call_template"], allow_loopback)
        {
            return Err(Review::Invalid);
        }
    }
    if activation.is_some() {
        for tool in &mut tools {
            normalize_plain_tool(id, tool).ok_or(Review::Invalid)?;
        }
    }
    if let Some((auth, discovery_url)) = header_auth {
        let discovery = url::Url::parse(discovery_url).map_err(|_| Review::Invalid)?;
        for tool in &mut tools {
            let template = &mut tool["tool_call_template"];
            let operation = url::Url::parse(template["url"].as_str().ok_or(Review::Invalid)?)
                .map_err(|_| Review::Invalid)?;
            if operation.origin() != discovery.origin() || operation == discovery {
                return Err(Review::Invalid);
            }
            // The approved descriptor keeps the saved placeholder. Dispatch resolves the key.
            template["auth"] = auth.clone();
        }
    }
    Ok(tools)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool() -> Value {
        json!({"name":"ping","inputs":{},"tool_call_template":{
            "call_template_type":"http","url":"https://example.org/ping"}})
    }

    #[test]
    fn utcp_intake_discovery_attempts() {
        // Generated by tooling/verify-utcp-discovery.mjs using the real bridge.
        let config = json!({"ownerId":"owner","id":"fixture","vaultVariables":{},
            "approvedToolDigest":"79fd15110c7997b4f1d13e721bc13e8e39c3ff82449ac2d0372e78edaa0b1be8",
            "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/ping"}});
        let body = json!({"tools":[tool()]}).to_string();
        let mut slot = Discovery::new(&config).unwrap();
        let old = slot.begin("owner").unwrap();
        let current = slot.begin("owner").unwrap();
        assert!(slot.begin("other").is_none());
        assert_eq!(slot.finish(old, b"invalid"), Review::Stale);
        assert_eq!(slot.finish(current, body.as_bytes()), Review::DigestMatches);
        let old = slot.begin("owner").unwrap();
        let mut changed = tool();
        changed["description"] = json!("changed");
        let body_changed = json!({"tools":[changed]}).to_string();
        assert_eq!(
            slot.finish(old, body_changed.as_bytes()),
            Review::NeedsReview
        );
        let old = slot.begin("owner").unwrap();
        let mut replaced = config.clone();
        replaced["ownerId"] = json!("other");
        replaced["approvedToolDigest"] = Value::Null;
        let mut slot = Discovery::new(&replaced).unwrap();
        let current = slot.begin("other").unwrap();
        assert_eq!(slot.finish(old, body.as_bytes()), Review::Stale);
        assert_eq!(slot.finish(current, body.as_bytes()), Review::NeedsReview);
        let current = slot.begin("other").unwrap();
        assert_eq!(slot.finish(current, b"{}"), Review::Invalid);
    }

    #[test]
    fn utcp_intake_approved_metadata() {
        let mut descriptor = tool();
        assert_eq!(validated_local_name("fixture", &descriptor), Some("ping"));
        for (key, value) in [
            ("tags", json!({})),
            ("tags", json!([42])),
            ("description", json!(false)),
            ("name", json!("fixture.")),
        ] {
            let mut bad = descriptor.clone();
            bad[key] = value;
            assert_eq!(validated_local_name("fixture", &bad), None);
        }
        descriptor["inputs"]["properties"] = json!([]);
        assert_eq!(validated_local_name("fixture", &descriptor), None);
        descriptor["inputs"]["properties"] = Value::Null;
        descriptor["tags"] = json!(["search"]);
        assert_eq!(validated_local_name("fixture", &descriptor), Some("ping"));
    }

    #[test]
    fn utcp_intake_invalid_names_before_digest() {
        for name in ["ping", ""] {
            let mut second = tool();
            second["name"] = json!(name);
            let body = json!({"tools":[tool(),second]}).to_string();
            assert_eq!(
                descriptors(body.as_bytes(), false, "fixture", None, None),
                Err(Review::InvalidNames)
            );
        }
    }

    #[test]
    fn utcp_intake_vault_json_descriptors() {
        let auth = json!({
            "auth_type":"api_key", "api_key":"${JAIT_API_KEY}", "location":"header", "var_name":"X-API-Key"
        });
        let mut document = json!({"utcp_version":"1.0.0","manual_version":"1.0.0","tools":[{
            "name":"ping", "description":"Ping the JSON fixture",
            "inputs":{"type":"object","properties":{}},
            "tool_call_template":{"name":"fixture_json","call_template_type":"http",
                "http_method":"GET","url":"https://example.org/ping"}
        }]});
        let convert = |doc: &Value, target| {
            descriptors(
                doc.to_string().as_bytes(),
                true,
                "fixture_json",
                Some(target),
                Some((&auth, "https://example.org/manual")),
            )
        };
        let tools = convert(&document, Target::Public).unwrap();
        let mut expected = document["tools"][0].clone();
        expected["name"] = json!("fixture_json.ping");
        expected["outputs"] = json!({});
        expected["tags"] = json!([]);
        expected["tool_call_template"]["auth"] = auth.clone();
        assert_eq!(tools, vec![expected]);
        let socket = "127.0.0.1:19876".parse().unwrap();
        assert_eq!(
            convert(&document, Target::Local(socket)),
            Err(Review::Invalid)
        );

        for url in [
            "https://example.org:444/ping",
            "https://example.com/ping",
            "https://example.org/manual",
            "https://localhost/ping",
        ] {
            document["tools"][0]["tool_call_template"]["url"] = json!(url);
            assert_eq!(convert(&document, Target::Public), Err(Review::Invalid));
        }
        document["tools"][0]["tool_call_template"]["url"] = json!("https://example.org/ping");
        let mut injected = document.clone();
        injected["tools"][0]["tool_call_template"]["auth"] = auth.clone();
        assert_eq!(convert(&injected, Target::Public), Err(Review::Invalid));

        let mut sibling = document["tools"][0].clone();
        sibling["name"] = json!("echo");
        sibling["tool_call_template"]["url"] = json!("https://example.org/echo");
        document["tools"].as_array_mut().unwrap().push(sibling);
        let tools = convert(&document, Target::Public).unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[1]["name"], "fixture_json.echo");
        assert!(
            tools
                .iter()
                .all(|tool| tool["tool_call_template"]["auth"] == auth)
        );

        for url in [
            "https://example.org:444/echo",
            "https://example.com/echo",
            "https://example.org/manual",
        ] {
            document["tools"][1]["tool_call_template"]["url"] = json!(url);
            assert_eq!(convert(&document, Target::Public), Err(Review::Invalid));
        }
        document["tools"][1]["tool_call_template"]["url"] = json!("https://example.org/echo");
        document["tools"][1]["tool_call_template"]["http_method"] = json!("POST");
        assert_eq!(convert(&document, Target::Public), Err(Review::Invalid));
    }

    #[test]
    fn utcp_intake_remote_urls_before_digest() {
        for (url, allowed) in [
            ("https://example.com/openapi.json", true),
            ("http://example.com/openapi.json", false),
            ("https://10.0.0.1/openapi.json", false),
            ("https://127.0.0.1/openapi.json", false),
            ("https://example.com/ping?api_key=literal", false),
            ("https://example.com/${API_KEY}", false),
            (
                "https://example.com/openapi.json#access_token=fixture",
                false,
            ),
        ] {
            let mut entry = tool();
            entry["tool_call_template"]["url"] = json!(url);
            let body = serde_json::to_vec(&json!({"tools": [entry]})).unwrap();
            let result = descriptors(&body, false, "", None, None);
            if allowed {
                assert!(result.is_ok(), "{url}");
            } else {
                assert!(matches!(result, Err(Review::Invalid)), "{url}");
            }
            assert_eq!(response_digest(&body, false).is_some(), allowed, "{url}");
        }
    }

    #[test]
    fn utcp_intake_discovery_limits() {
        let check =
            |tools: Value| response_digest(json!({"tools":tools}).to_string().as_bytes(), false);
        for tools in [json!([]), json!([tool(), tool()]), json!(null)] {
            assert!(check(tools).is_none());
        }
        for (field, value) in [
            ("name", json!("")),
            ("inputs", json!([])),
            (
                "tool_call_template",
                json!({"call_template_type":"cli","url":"https://example.org"}),
            ),
            (
                "tool_call_template",
                json!({"call_template_type":"http","url":"http://127.0.0.1"}),
            ),
        ] {
            let mut bad = tool();
            bad[field] = value;
            assert!(check(json!([bad])).is_none());
        }
        let mut many: Vec<_> = (0..1000)
            .map(|i| {
                let mut t = tool();
                t["name"] = json!(i.to_string());
                t
            })
            .collect();
        assert!(check(json!(many)).is_some());
        many.push(tool());
        assert!(check(json!(many)).is_none());
        let mut body = json!({"tools":[tool()]}).to_string().into_bytes();
        body.resize(2_000_000, b' ');
        assert!(response_digest(&body, false).is_some());
        body.push(b' ');
        assert!(response_digest(&body, false).is_none());
    }
}

#[test]
fn utcp_intake_startup_selection() {
    use serde_json::json;
    let row = |id: &str, owner: &str, enabled: bool| {
        json!({
            "id":id,"ownerId":owner,"enabled":enabled,"vaultVariables":{},
            "callTemplate":{"name":id,"call_template_type":"http","url":"https://example.org/manual"}
        })
    };
    let enabled = row("shared", "first", true);
    let unique = row("unique", "second", true);
    let disabled = row("disabled", "first", false);
    for active in [true, false] {
        let sibling = row("shared", "second", active);
        for pair in [[&enabled, &sibling], [&sibling, &enabled]] {
            let doc = json!({"manuals":[pair[0], unique, disabled, pair[1]]});
            let plan = super::startup_plan(&doc).unwrap();
            assert_eq!(plan.unsupported, if active { 2 } else { 1 });
            assert_eq!(plan.offline, [&unique]);
            let mut slot = Discovery::new(plan.offline[0]).unwrap();
            assert!(slot.begin("first").is_none());
            let attempt = slot.begin("second").unwrap();
            let response = include_bytes!("../../../tests/fixtures/utcp-collision.json");
            assert_eq!(slot.finish(attempt, response), Review::NeedsReview);
        }
    }
}
