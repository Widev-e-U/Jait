//! Exercise the real registry with an isolated, non-executable tool batch.
use super::{Attempt, Discovery, Review, digest};
use crate::tools::registry::{ExecutePort, RegisteredTool, ToolRegistry};
use serde_json::{Value, json};
use std::{collections::HashSet, rc::Rc};

fn inert() -> ExecutePort<()> {
    Rc::new(|_, _, _| panic!("offline UTCP test attempted execution"))
}

fn tool_definition(config: &Value, descriptor: &Value) -> Option<Value> {
    let id = config["id"].as_str()?;
    let manual = config["name"].as_str()?;
    let raw = descriptor["name"].as_str()?;
    let local = raw.strip_prefix(&format!("{id}.")).unwrap_or(raw);
    if local.is_empty() {
        return None;
    }
    let mut parameters = descriptor["inputs"].clone();
    parameters.as_object()?;
    parameters["type"] = json!("object");
    if parameters["properties"].is_null() {
        parameters["properties"] = json!({});
    }
    parameters["properties"].as_object()?;
    parameters["required"] = Value::Array(
        parameters["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v.is_string())
            .cloned()
            .collect(),
    );
    let description = match descriptor.get("description") {
        Some(value) => value.as_str()?,
        None => "undefined",
    };
    let mut capabilities = vec![descriptor["description"].clone()];
    if !descriptor["tags"].is_null() {
        for tag in descriptor["tags"].as_array()? {
            capabilities.push(json!(tag.as_str()?));
        }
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

#[test]
fn utcp_intake_parameter_metadata() {
    let config = json!({"id":"fixture","name":"Fixture","ownerId":"owner"});
    let mut descriptor = json!({"name":"fixture.lookup","description":"Find","tags":["search"],
        "inputs":{"additionalProperties":false,"properties":{"key":{"type":"string"}},"required":[false,"key",3]}});
    let definition = tool_definition(&config, &descriptor).unwrap();
    assert_eq!(
        definition["parameters"],
        json!({"type":"object","additionalProperties":false,
        "properties":{"key":{"type":"string"}},"required":["key"]})
    );
    assert_eq!(
        definition["discovery"]["capabilities"],
        json!(["Find", "search"])
    );
    descriptor["tags"] = json!([42]);
    assert!(tool_definition(&config, &descriptor).is_none());
}

impl Discovery<'_> {
    fn install_offline(
        &mut self,
        attempt: Attempt,
        body: &[u8],
        registry: &mut ToolRegistry<()>,
    ) -> Option<usize> {
        self.install_handles(attempt, body, registry)
            .ok()
            .map(|tools| tools.len())
    }

    fn install_handles(
        &mut self,
        attempt: Attempt,
        body: &[u8],
        registry: &mut ToolRegistry<()>,
    ) -> Result<Vec<Rc<RegisteredTool<()>>>, Review> {
        let tools = self.approved_tools(attempt, body)?;
        let mut names = HashSet::new();
        let mut batch = Vec::new();
        for descriptor in tools {
            let definition = tool_definition(self.config, &descriptor).ok_or(Review::Invalid)?;
            let name = definition["name"].as_str().ok_or(Review::Invalid)?;
            if registry.has(name) || !names.insert(name.to_owned()) {
                return Err(Review::Invalid);
            }
            batch.push(definition);
        }
        let mut handles = Vec::with_capacity(batch.len());
        for definition in batch {
            let name = definition["name"].as_str().unwrap().to_owned();
            registry.register(definition, inert());
            handles.push(registry.get(&name).expect("just registered"));
        }
        Ok(handles)
    }
}

#[test]
fn utcp_intake_batch_collisions() {
    let mut manual: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/utcp-collision.json"
    ))
    .unwrap();
    let mut config = json!({"id":"fixture","name":"Fixture","ownerId":"owner","vaultVariables":{},
        "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/manual"},
        "approvedToolDigest":manual.as_object_mut().unwrap().remove("digest").unwrap()});
    let registry = || ToolRegistry::<()>::new(Rc::new(|| "id".into()));
    let mut empty = registry();
    assert_eq!(
        super::response_digest(manual.to_string().as_bytes(), false).as_deref(),
        Some(config["approvedToolDigest"].as_str().unwrap())
    );
    let mut slot = Discovery::new(&config).unwrap();
    assert!(slot.begin("other").is_none());
    let attempt = slot.begin("owner").unwrap();
    let body = manual.to_string();
    assert_eq!(
        slot.install_offline(attempt, body.as_bytes(), &mut empty),
        None
    );
    assert!(empty.list_names().is_empty());

    manual["tools"][1]["name"] = json!("fixture.second");
    let body = manual.to_string();
    let attempt = slot.begin("owner").unwrap();
    assert_eq!(
        slot.install_offline(attempt, body.as_bytes(), &mut empty),
        None
    );
    assert!(empty.list_names().is_empty());
    config["approvedToolDigest"] = json!(digest(manual["tools"].as_array().unwrap()).unwrap());
    let mut slot = Discovery::new(&config).unwrap();
    let occupied = "utcp.fixture.second";
    for compatibility in [false, true] {
        let mut existing = registry();
        let definition = json!({"name":occupied});
        if compatibility {
            existing.register_compatibility(definition, inert());
        } else {
            existing.register(definition, inert());
        }
        let before = existing.get(occupied).unwrap();
        let attempt = slot.begin("owner").unwrap();
        assert_eq!(
            slot.install_offline(attempt, body.as_bytes(), &mut existing),
            None
        );
        assert!(Rc::ptr_eq(&before, &existing.get(occupied).unwrap()));
        assert!(!existing.has("utcp.fixture.ping"));
    }
    let old = slot.begin("owner").unwrap();
    let current = slot.begin("owner").unwrap();
    assert_eq!(slot.install_offline(old, body.as_bytes(), &mut empty), None);
    assert_eq!(
        slot.install_offline(current, body.as_bytes(), &mut empty),
        Some(2)
    );
    assert_eq!(empty.list_names(), ["utcp.fixture.ping", occupied]);
    for entry in empty.list() {
        let tool = &entry.definition;
        assert_eq!(tool["sourceMetadata"]["ownerId"], "owner");
        assert_eq!(tool["source"], "utcp");
        assert_eq!(tool["tier"], "external");
        assert_eq!(tool["risk"], "high");
        assert_eq!(tool["defaultConsentLevel"], "dangerous");
    }
}

// A removed slot cannot be reused, even by its original owner.
pub(super) struct OfflineManual<'a> {
    slot: Option<Discovery<'a>>,
    pub(super) registry: &'a mut ToolRegistry<()>,
    installed: Vec<Rc<RegisteredTool<()>>>,
}

impl<'a> OfflineManual<'a> {
    pub(super) fn activate(
        mut slot: Discovery<'a>,
        attempt: Attempt,
        body: &[u8],
        registry: &'a mut ToolRegistry<()>,
    ) -> Result<Self, Review> {
        let installed = slot.install_handles(attempt, body, registry)?;
        Ok(Self {
            slot: Some(slot),
            registry,
            installed,
        })
    }

    pub(super) fn count(&self) -> usize {
        self.installed.len()
    }

    fn revoke(&mut self) {
        for entry in self.installed.drain(..) {
            let name = entry.definition["name"].as_str().unwrap();
            if self
                .registry
                .get(name)
                .is_some_and(|now| Rc::ptr_eq(&now, &entry))
            {
                self.registry.unregister(name);
            }
        }
    }

    // Capture the immutable config at open. A replacement can be value-equal.
    fn finish_review(&mut self, opened: &Value, body: &[u8]) -> Review {
        let Some(slot) = &self.slot else {
            return Review::Stale;
        };
        if !std::ptr::eq(opened, slot.config) || slot.current.is_some() {
            return Review::Stale;
        }
        match slot.review_body(body) {
            Ok(_) => Review::DigestMatches,
            Err(Review::NeedsReview) => {
                self.revoke();
                Review::NeedsReview
            }
            Err(error) => error,
        }
    }

    fn reconnect(&mut self, owner: &str) -> Option<Attempt> {
        let attempt = self.slot.as_mut()?.begin(owner)?;
        self.revoke();
        Some(attempt)
    }

    fn complete(&mut self, attempt: Attempt, body: &[u8]) -> Option<usize> {
        self.installed = self
            .slot
            .as_mut()?
            .install_handles(attempt, body, self.registry)
            .ok()?;
        Some(self.installed.len())
    }

    pub(super) fn remove(&mut self, owner: &str) -> Option<()> {
        if self.slot.as_ref()?.config["ownerId"].as_str() != Some(owner) {
            return None;
        }
        self.slot = None;
        self.revoke();
        Some(())
    }
}

impl Drop for OfflineManual<'_> {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[test]
fn utcp_intake_scoped_revocation() {
    check_revocation(false);
}

#[test]
fn utcp_intake_changed_call_definition() {
    check_revocation(true);
}

fn check_revocation(review_change: bool) {
    let mut body: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/utcp-collision.json"
    ))
    .unwrap();
    body.as_object_mut().unwrap().remove("digest");
    body["tools"][1]["name"] = json!("fixture.second");
    let config = json!({"id":"fixture","ownerId":"owner","name":"Fixture","vaultVariables":{},
        "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/manual"},
        "approvedToolDigest":digest(body["tools"].as_array().unwrap()).unwrap()});
    let approved = body.to_string();
    let mut registry = ToolRegistry::new(Rc::new(|| "id".into()));
    let mut manual = OfflineManual {
        slot: Some(Discovery::new(&config).unwrap()),
        registry: &mut registry,
        installed: vec![],
    };
    let ping = "utcp.fixture.ping";
    let second = "utcp.fixture.second";
    let other = "utcp.fixture.other";
    manual.registry.register(json!({"name":other}), inert());
    let first = manual.reconnect("owner").unwrap();
    assert!(manual.remove("other").is_none());
    assert_eq!(manual.complete(first, approved.as_bytes()), Some(2));
    assert!(manual.reconnect("other").is_none());
    assert!(manual.registry.has(ping));
    let retry = manual.reconnect("owner").unwrap();
    assert_eq!(manual.registry.list_names(), [other]);
    body["tools"][0]["description"] = json!("changed");
    assert_eq!(manual.complete(retry, body.to_string().as_bytes()), None);
    assert_eq!(manual.registry.list_names(), [other]);
    let late = manual.reconnect("owner").unwrap();
    let current = manual.reconnect("owner").unwrap();
    assert_eq!(manual.complete(current, approved.as_bytes()), Some(2));
    assert_eq!(manual.complete(late, approved.as_bytes()), None);
    manual.registry.register(json!({"name":ping}), inert());
    let replacement = manual.registry.get(ping).unwrap();
    if review_change {
        let changed = body.to_string();
        let previous = config.clone();
        assert_eq!(
            manual.finish_review(&previous, changed.as_bytes()),
            Review::Stale
        );
        assert_eq!(
            manual.finish_review(&config, approved.as_bytes()),
            Review::DigestMatches
        );
        assert_eq!(manual.finish_review(&config, b"{"), Review::Invalid);
        assert!(manual.registry.has(second));
        assert_eq!(
            manual.finish_review(&config, changed.as_bytes()),
            Review::NeedsReview
        );
        assert!(!manual.registry.has(second));
        assert!(manual.registry.has(other));
        assert!(Rc::ptr_eq(
            &replacement,
            &manual.registry.get(ping).unwrap()
        ));
    }
    manual.remove("owner").unwrap();
    assert!(!manual.registry.has(second));
    assert!(manual.registry.has(other));
    assert!(Rc::ptr_eq(
        &replacement,
        &manual.registry.get(ping).unwrap()
    ));
    assert!(manual.reconnect("owner").is_none());
    drop(manual);

    let mut fresh = ToolRegistry::new(Rc::new(|| "id".into()));
    let mut pending = OfflineManual {
        slot: Some(Discovery::new(&config).unwrap()),
        registry: &mut fresh,
        installed: vec![],
    };
    let late = pending.reconnect("owner").unwrap();
    assert_eq!(
        pending.finish_review(&config, approved.as_bytes()),
        Review::Stale
    );
    pending.remove("owner").unwrap();
    assert_eq!(
        pending.finish_review(&config, approved.as_bytes()),
        Review::Stale
    );
    assert_eq!(pending.complete(late, approved.as_bytes()), None);
    assert!(pending.registry.list_names().is_empty());
}

#[test]
fn utcp_intake_openapi_registration() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-openapi.json")).unwrap();
    let config = json!({"id":"fixture","name":"Fixture","ownerId":"owner","vaultVariables":{},
        "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/manual"},
        "approvedToolDigest":fixture["digest"]});
    let mut slot = Discovery::new(&config).unwrap();
    let mut registry = ToolRegistry::<()>::new(Rc::new(|| "id".into()));
    let body = fixture["document"].to_string();
    let mut changed = fixture["document"].clone();
    changed["paths"]["/ping"]["get"]["description"] = json!("Updated service");
    let mut mixed = fixture["document"].clone();
    mixed["tools"] = json!([]);
    assert!(slot.begin("other").is_none());
    let old = slot.begin("owner").unwrap();
    let current = slot.begin("owner").unwrap();
    assert_eq!(
        slot.install_offline(old, body.as_bytes(), &mut registry),
        None
    );
    assert_eq!(
        slot.install_offline(current, changed.to_string().as_bytes(), &mut registry),
        None
    );
    let attempt = slot.begin("owner").unwrap();
    assert_eq!(
        slot.install_offline(attempt, mixed.to_string().as_bytes(), &mut registry),
        None
    );
    assert!(registry.list_names().is_empty());
    let attempt = slot.begin("owner").unwrap();
    assert_eq!(
        slot.install_offline(attempt, body.as_bytes(), &mut registry),
        Some(1)
    );
    let name = "utcp.fixture.ping";
    assert_eq!(registry.list_names(), [name]);
    let entry = registry.get(name).unwrap();
    // Compare the wrapper and registry separately, as in verify-utcp-openapi.mjs.
    let descriptors = super::descriptors(body.as_bytes(), false, "fixture").unwrap();
    assert_eq!(descriptors.len(), 1);
    assert_eq!(
        tool_definition(&config, &descriptors[0]).unwrap(),
        fixture["definition"]
    );
    let mut registered = fixture["definition"].clone();
    registered["page"] = json!("settings");
    assert_eq!(entry.definition, registered);
    assert_eq!(entry.definition["sourceMetadata"]["ownerId"], "owner");
    assert_eq!(entry.definition["defaultConsentLevel"], "dangerous");
    let attempt = slot.begin("owner").unwrap();
    assert_eq!(
        slot.install_offline(attempt, body.as_bytes(), &mut registry),
        None
    );
    assert!(Rc::ptr_eq(&entry, &registry.get(name).unwrap()));
}

#[test]
fn utcp_intake_deferred_selection() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-openapi.json")).unwrap();
    let mut registry = ToolRegistry::<()>::new(Rc::new(|| "id".into()));
    registry.register(fixture["definition"].clone(), inert());
    let entry = registry.get("utcp.fixture.ping").unwrap();
    let matches = registry.search("ping", &Default::default());
    assert_eq!(matches.len(), 1);
    assert!(Rc::ptr_eq(&matches[0], &entry));
    let control = "mcp.control.ping";
    for (name, tier, source) in [
        ("core.ping", "core", "builtin"),
        (control, "external", "mcp"),
    ] {
        registry.register(
            json!({"name":name,"tier":tier,"source":source,"description":"Ping",
            "parameters":fixture["definition"]["parameters"]}),
            inert(),
        );
    }
    let selected = registry.select_for_llm("ping", HashSet::new(), 10.0);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].definition["name"], control);
    assert!(
        registry
            .select_for_llm("ping", HashSet::from([control.to_owned()]), 10.0)
            .is_empty()
    );
    assert!(Rc::ptr_eq(
        &entry,
        &registry.get("utcp.fixture.ping").unwrap()
    ));
}

fn visibility_registry() -> ToolRegistry<()> {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-openapi.json")).unwrap();
    let mut registry = ToolRegistry::<()>::new(Rc::new(|| "id".into()));
    registry.register(fixture["definition"].clone(), inert());
    let mut unknown = fixture["definition"].clone();
    unknown["name"] = json!("utcp.unknown.ping");
    unknown.as_object_mut().unwrap().remove("sourceMetadata");
    registry.register(unknown, inert());
    registry
}

#[test]
fn utcp_intake_registered_visibility() {
    use crate::tools::meta_tools::{list_registered, search_registered};
    let registry = visibility_registry();
    let name = "utcp.fixture.ping";
    assert!(registry.list_for_mcp(&HashSet::new()).is_empty());
    let input = json!({"query":"ping","userId":"owner"});
    for mcp in [false, true] {
        for user in [Some("owner"), Some("other"), Some(""), None] {
            for disabled in [HashSet::new(), HashSet::from([name.to_owned()])] {
                let visible = user == Some("owner") && disabled.is_empty();
                let list = list_registered(&registry, &disabled, &input, mcp, user)
                    .data
                    .unwrap();
                assert_eq!(list["total"], usize::from(visible));
                assert_eq!(list["catalogue"].as_str().unwrap().contains(name), visible);
                let found = search_registered(&registry, &disabled, &input, mcp, user)
                    .data
                    .unwrap();
                assert_eq!(
                    found["matches"].as_array().unwrap().len(),
                    usize::from(visible)
                );
                if visible {
                    assert_eq!(found["matches"][0]["name"], name);
                }
            }
        }
    }
}

#[test]
fn utcp_intake_catalog_visibility() {
    use crate::tools::catalog::{CatalogTool, NativeCatalog};
    let registry = visibility_registry();
    let name = "utcp.fixture.ping";
    for origin in ["mcp-client", "agent"] {
        for user_id in [Some("owner"), Some("other"), Some(""), None] {
            for disabled in [HashSet::new(), HashSet::from([name.to_owned()])] {
                let catalog = CatalogTool::new(NativeCatalog {
                    registry: &registry,
                    user_id,
                    disabled: &disabled,
                });
                for scope in [None, Some(json!([])), Some(json!([name]))] {
                    let mut caller = json!({"requestedBy":origin});
                    let visible = user_id == Some("owner")
                        && disabled.is_empty()
                        && scope.as_ref().is_none_or(|s| s[0] == name);
                    if let Some(scope) = scope {
                        caller["handoffToolScope"] = scope;
                    }
                    let page =
                        catalog.execute(&json!({"pageId":"settings","userId":"owner"}), &caller);
                    let search =
                        catalog.execute(&json!({"query":"ping","userId":"owner"}), &caller);
                    let settings = &page["data"]["pages"][0];
                    assert_eq!(settings["toolCount"], usize::from(visible));
                    for items in [&settings["tools"], &search["data"]["matches"]] {
                        assert_eq!(items.as_array().unwrap().len(), usize::from(visible));
                        if visible {
                            assert_eq!(items[0]["name"], name);
                        }
                    }
                    for result in [page, search] {
                        let data = result["data"].to_string();
                        assert!(!data.contains("utcp.unknown.ping"));
                        assert_eq!(data.contains(name), visible);
                    }
                }
            }
        }
    }
}
