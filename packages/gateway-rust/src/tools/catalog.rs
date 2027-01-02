//! Live capability catalog over an explicit registry port. Search ranking and
//! MCP exposure belong to the registry; this adapter never activates a tool.
use super::registry::{SearchOptions, ToolRegistry};
use crate::text::js_trim;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};
pub fn source_data() -> &'static Value {
    static DATA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("catalog-data.json")).expect("catalog source data")
    });
    &DATA
}
pub fn metadata() -> &'static Value {
    &source_data()["metadata"]
}

const COMMON_WORDS: &[&str] = &[
    "the", "for", "with", "jait", "can", "you", "harness", "want", "would", "please", "zum", "zur",
    "mit", "den", "das", "der", "die", "dem", "ein", "eine", "einen", "und", "ich", "will",
    "gerne", "meinem", "meine", "meinen",
];
fn terms(text: &str) -> HashSet<String> {
    let lowered: String = text.chars().take(1000).collect::<String>().to_lowercase();
    let mut tokens: Vec<String> = vec![];
    let mut current = String::new();
    for ch in lowered.chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
        .into_iter()
        .filter(|word| {
            word == "pc"
                || (word.encode_utf16().count() > 2 && !COMMON_WORDS.contains(&word.as_str()))
        })
        .collect()
}
fn overlap(query: &HashSet<String>, text: &str) -> usize {
    terms(text)
        .iter()
        .filter(|word| query.contains(*word))
        .count()
}
fn integration_setup(integration: &str) -> Option<Value> {
    let (href, label) = match integration {
        "messenger" => ("/messenger", "Connect Matrix in Messenger"),
        "email" => ("/settings?tab=email", "Connect a mailbox"),
        "outlook" => ("/settings?tab=email", "Connect Outlook"),
        "calendar" => ("/settings?tab=email", "Connect a calendar"),
        "meetingRecording" => ("/settings?tab=voice&q=Parakeet", "Set up meeting recording"),
        _ => return None,
    };
    Some(json!({"href":href,"label":label}))
}
fn ids() -> impl Iterator<Item = &'static str> {
    source_data()["ids"]
        .as_array()
        .expect("page ids")
        .iter()
        .map(|v| v.as_str().unwrap())
}
fn feature_ref(page: &Value, name: &str) -> bool {
    page["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["toolRefs"].as_array().unwrap().iter().any(|n| n == name))
}
fn name(tool: &Value) -> &str {
    tool["name"].as_str().expect("typed tool name")
}
pub(crate) fn page_for(tool: &Value) -> Option<&str> {
    if let Some(page) = tool["page"].as_str() {
        return Some(page);
    }
    let name = name(tool);
    let mut matched = None;
    let mut length = 0;
    for id in ids() {
        for prefix in source_data()["pages"][id]["toolPrefixes"]
            .as_array()
            .unwrap()
        {
            let prefix = prefix.as_str().unwrap();
            if name.starts_with(prefix) && (matched.is_none() || prefix.len() > length) {
                matched = Some(id);
                length = prefix.len();
            }
        }
    }
    if matched.is_some() {
        return matched;
    }
    for id in ids() {
        if feature_ref(&source_data()["pages"][id], name) {
            return Some(id);
        }
    }
    match tool["category"].as_str()? {
        "terminal" | "filesystem" | "surfaces" | "screen" | "browser" | "web" | "voice" => {
            Some("chat")
        }
        "agent" => Some("threads"),
        "scheduler" => Some("jobs"),
        "memory" => Some("memory"),
        "network" => Some("network"),
        "channels" | "gateway" | "os" | "meta" | "external" => Some("settings"),
        _ => None,
    }
}
fn is_page_tool(tool: &Value, id: &str) -> bool {
    page_for(tool) == Some(id) || feature_ref(&source_data()["pages"][id], name(tool))
}
pub trait CatalogRegistry {
    /// Only the execution context may supply an identity. A native registry
    /// already bound to a principal keeps that principal for every listing.
    fn caller<'a>(&'a self, context: &'a Value) -> Option<&'a str> {
        context["userId"].as_str()
    }
    fn list(&self, mcp: bool) -> Vec<Value>;
    fn search(&self, query: &str, candidates: Vec<Value>, limit: usize) -> Vec<Value>;
}
pub(crate) struct NativeCatalog<'a, C> {
    pub registry: &'a ToolRegistry<C>,
    pub user_id: Option<&'a str>,
    pub disabled: &'a HashSet<String>,
}

impl<C: Clone> CatalogRegistry for NativeCatalog<'_, C> {
    fn caller<'a>(&'a self, _context: &'a Value) -> Option<&'a str> {
        self.user_id
    }
    fn list(&self, mcp: bool) -> Vec<Value> {
        self.registry
            .discovery_candidates(self.disabled, mcp, self.user_id)
            .iter()
            .map(|tool| tool.definition.clone())
            .collect()
    }

    fn search(&self, query: &str, candidates: Vec<Value>, limit: usize) -> Vec<Value> {
        let candidates = candidates
            .iter()
            .filter_map(|tool| self.registry.get(name(tool)))
            .collect();
        self.registry
            .search(
                query,
                &SearchOptions {
                    candidates: Some(candidates),
                    limit: Some(limit as f64),
                    disabled_tools: self.disabled.clone(),
                },
            )
            .iter()
            .map(|tool| tool.definition.clone())
            .collect()
    }
}

/// Direct routes are supplied by the authenticated transport. They describe
/// actions outside this registry and never install an executor or a schema.
pub(crate) type DirectTools = std::collections::BTreeMap<String, &'static str>;

pub struct CatalogTool<R> {
    pub registry: R,
}
impl<R: CatalogRegistry> CatalogTool<R> {
    pub fn new(registry: R) -> Self {
        Self { registry }
    }
    pub fn execute(&self, input: &Value, context: &Value) -> Value {
        self.execute_with_direct(input, context, &DirectTools::new())
    }

    pub(crate) fn execute_with_direct(
        &self,
        input: &Value,
        context: &Value,
        direct: &DirectTools,
    ) -> Value {
        let mcp = context["requestedBy"] == "mcp-client";
        let owner = self.registry.caller(context);
        let mut registered = self.registry.list(mcp);
        // Apply the owner boundary before computing page counts, schema or
        // search candidates, including when a registry returns a broad list.
        registered
            .retain(|d| d["source"] != "utcp" || super::registry::matches_utcp_owner(d, owner));
        let handoff_scope: Option<HashSet<String>> =
            context["handoffToolScope"].as_array().map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        let tools: Vec<Value> = registered
            .iter()
            .filter(|tool| {
                handoff_scope
                    .as_ref()
                    .is_none_or(|scope: &HashSet<String>| scope.contains(name(tool)))
            })
            .cloned()
            .collect();
        let available_names: HashSet<&str> = tools
            .iter()
            .map(name)
            .chain(direct.keys().map(String::as_str).filter(|name| {
                handoff_scope
                    .as_ref()
                    .is_none_or(|scope| scope.contains(*name))
            }))
            .collect();
        let account = context.get("account");
        let integration_availability = |integration: &str| -> String {
            account
                .and_then(|account| account["integrationAvailability"].get(integration))
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string()
        };
        let offset = input["toolOffset"].as_f64().unwrap_or(0.0).floor().max(0.0) as usize;
        let query = js_trim(
            &input["query"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(1000)
                .collect::<String>()
                .to_lowercase(),
        )
        .to_string();
        let words = terms(&query);
        let page_id = input["pageId"].as_str().filter(|s| !s.is_empty());
        let mut detailed: Vec<Value> = vec![];
        for id in ids().filter(|id| page_id.is_none_or(|wanted| wanted == *id)) {
            let page = &source_data()["pages"][id];
            let destinations: Vec<Value> = super::links::destinations()
                .iter()
                .filter(|destination| destination["pageId"] == id)
                .cloned()
                .collect();
            let resolved: Vec<&Value> = tools.iter().filter(|t| is_page_tool(t, id)).collect();
            let page_integration = page["integration"].as_str();
            let availability = match page_integration {
                Some(integration) => integration_availability(integration),
                None => "available".to_string(),
            };
            let features: Vec<Value> = page["features"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| {
                    let integration = f["integration"].as_str().or(page_integration);
                    let feature_availability = match integration {
                        Some(integration) => integration_availability(integration),
                        None => "available".to_string(),
                    };
                    let refs: Vec<_> = f["toolRefs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|name| match name {
                            "terminal.run" if available_names.contains("jait.terminal") => {
                                "jait.terminal"
                            }
                            _ => name,
                        })
                        .collect();
                    let (available, missing): (Vec<_>, Vec<_>) = refs
                        .iter()
                        .copied()
                        .partition(|name| available_names.contains(name));
                    let restricted = !refs.is_empty()
                        && available.is_empty()
                        && feature_availability == "available";
                    let feature_score = f["examples"]
                        .as_array()
                        .map(|examples| {
                            examples
                                .iter()
                                .map(|example| overlap(&words, example.as_str().unwrap_or("")) * 4)
                                .max()
                                .unwrap_or(0)
                        })
                        .unwrap_or(0)
                        + overlap(&words, f["description"].as_str().unwrap_or("")).min(2);
                    let mut feature = f.clone();
                    feature["availability"] = json!(if restricted {
                        "restricted"
                    } else {
                        &feature_availability
                    });
                    if let Some(integration) = integration
                        && let Some(setup) = integration_setup(integration)
                    {
                        feature["setup"] = setup;
                    }
                    if integration.is_some() {
                        feature["integrationAvailability"] = json!(feature_availability);
                    }
                    feature["toolAvailability"] = json!(if refs.is_empty() {
                        "ui-only"
                    } else if available.is_empty() {
                        "unavailable"
                    } else if missing.is_empty() {
                        "available"
                    } else {
                        "partial"
                    });
                    let routes: DirectTools = available
                        .iter()
                        .filter_map(|name| {
                            direct.get(*name).map(|route| (name.to_string(), *route))
                        })
                        .collect();
                    if !routes.is_empty() {
                        feature["directTools"] = json!(routes);
                    }
                    feature["toolRefs"] = json!(refs);
                    feature["availableToolRefs"] = json!(available);
                    feature["missingToolRefs"] = json!(missing);
                    feature["featureScore"] = json!(feature_score);
                    feature
                })
                .collect();
            let page_score = (overlap(
                &words,
                &format!("{id} {}", page["title"].as_str().unwrap_or("")),
            ) * 4)
                .max(
                    page["examples"]
                        .as_array()
                        .map(|examples| {
                            examples
                                .iter()
                                .map(|example| overlap(&words, example.as_str().unwrap_or("")) * 3)
                                .max()
                                .unwrap_or(0)
                        })
                        .unwrap_or(0),
                )
                + overlap(&words, page["description"].as_str().unwrap_or("")).min(2);
            let score = page_score.max(
                features
                    .iter()
                    .map(|f| f["featureScore"].as_u64().unwrap_or(0) as usize)
                    .max()
                    .unwrap_or(0),
            );
            let listed: Vec<Value> = resolved
                .iter()
                .skip(offset)
                .take(15)
                .map(|t| {
                    json!({"name":t["name"],"risk":t.get("risk").filter(|v|!v.is_null()).cloned().unwrap_or(json!("low")),"consent":t.get("defaultConsentLevel").filter(|v|!v.is_null()).cloned().unwrap_or(json!("none"))})
                })
                .collect();
            let mut out = json!({"id":id,"title":page["title"],"description":page["description"],"examples":page["examples"],"availability":availability,"link":{"pageId":id,"title":page["title"],"href":page["path"]},"destinationCount":destinations.len(),"destinations":destinations,"features":features,"toolCount":resolved.len(),"hasMoreTools":resolved.len()>offset.saturating_add(15),"tools":listed,"score":score});
            if let Some(integration) = page_integration
                && let Some(setup) = integration_setup(integration)
            {
                out["setup"] = setup;
            }
            if let Some(parameters) = page.get("queryParameters") {
                out["queryParameters"] = parameters.clone();
            }
            detailed.push(out);
        }
        detailed.sort_by(|a, b| b["score"].as_u64().cmp(&a["score"].as_u64()));
        let can_surface = |page: &Value| {
            matches!(
                page["availability"].as_str(),
                Some("available") | Some("unknown")
            )
        };
        let fallback_tools: Vec<Value> = if !words.is_empty()
            && page_id.is_none()
            && detailed
                .first()
                .and_then(|p| p["score"].as_u64())
                .unwrap_or(0)
                < 4
        {
            let candidates: Vec<Value> = tools
                .iter()
                .filter(|tool| {
                    detailed.iter().any(|page| {
                        can_surface(page) && is_page_tool(tool, page["id"].as_str().unwrap())
                    })
                })
                .cloned()
                .collect();
            self.registry.search(&query, candidates, 3)
        } else {
            vec![]
        };
        let selected_pages: Vec<Value> = if !words.is_empty() && page_id.is_none() {
            detailed
                .iter()
                .filter(|page| {
                    page["score"].as_u64().unwrap_or(0) > 0
                        || fallback_tools
                            .iter()
                            .any(|tool| is_page_tool(tool, page["id"].as_str().unwrap()))
                })
                .take(3)
                .cloned()
                .collect()
        } else {
            detailed.clone()
        };
        let strongest_feature_score = selected_pages
            .iter()
            .flat_map(|page| {
                page["features"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| f["featureScore"].as_u64().unwrap_or(0))
            })
            .max()
            .unwrap_or(0);
        let minimum_feature_score = (strongest_feature_score * 2).div_ceil(3);
        let recommendations: Vec<Value> = if words.is_empty() {
            vec![]
        } else {
            let fallback_is_empty = fallback_tools.is_empty();
            let mut recs: Vec<Value> = selected_pages
                .iter()
                .flat_map(|page| {
                    let page_score = page["score"].as_u64().unwrap_or(0);
                    page["features"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(move |feature| {
                            let feature_score = feature["featureScore"].as_u64().unwrap_or(0);
                            feature_score >= minimum_feature_score
                                && (feature_score >= 4
                                    || (feature_score > 0
                                        && feature_score == page_score
                                        && fallback_is_empty))
                        })
                        .map(move |feature| {
                            let mut rec = json!({
                                "pageId": page["id"],
                                "featureId": feature["id"],
                                "description": feature["description"],
                                "href": feature.get("href").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| page["link"]["href"].clone()),
                                "availability": feature["availability"],
                                "availableToolRefs": if feature["availability"] == "available" {
                                    feature["availableToolRefs"].clone()
                                } else {
                                    json!([])
                                },
                                "score": feature["featureScore"],
                            });
                            rec["toolAvailability"] = feature["toolAvailability"].clone();
                            if let Some(routes) = feature.get("directTools") {
                                rec["directTools"] = routes.clone();
                            }
                            if let Some(setup) = feature.get("setup") {
                                rec["setup"] = setup.clone();
                            }
                            rec
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
            recs.sort_by(|a, b| b["score"].as_u64().cmp(&a["score"].as_u64()));
            recs.truncate(3);
            recs.into_iter()
                .map(|mut rec| {
                    rec.as_object_mut().unwrap().remove("score");
                    rec
                })
                .collect()
        };
        let pages: Vec<Value> = selected_pages
            .iter()
            .map(|page| {
                let mut page = page.clone();
                page.as_object_mut().unwrap().remove("score");
                for feature in page["features"].as_array_mut().unwrap() {
                    feature.as_object_mut().unwrap().remove("featureScore");
                }
                if page_id.is_some() {
                    page
                } else {
                    let mut summary = json!({
                        "id": page["id"], "title": page["title"], "description": page["description"],
                        "link": page["link"], "toolCount": page["toolCount"],
                        "destinationCount": page["destinationCount"],
                        "availability": page["availability"],
                    });
                    if let Some(setup) = page.get("setup") {
                        summary["setup"] = setup.clone();
                    }
                    if !query.is_empty() {
                        summary["destinations"] = page["destinations"].clone();
                    }
                    summary
                }
            })
            .collect();
        let unavailable_feature_tools: HashSet<String> = selected_pages
            .iter()
            .flat_map(|page| page["features"].as_array().unwrap().iter())
            .filter(|feature| {
                feature.get("integration").is_some() && feature["availability"] == "needs-setup"
            })
            .flat_map(|feature| {
                feature["toolRefs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|n| n.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .collect();
        let candidates: Vec<Value> = tools
            .iter()
            .filter(|tool| {
                !unavailable_feature_tools.contains(name(tool))
                    && selected_pages.iter().any(|page| {
                        can_surface(page) && is_page_tool(tool, page["id"].as_str().unwrap())
                    })
            })
            .cloned()
            .collect();
        let by_name: std::collections::HashMap<String, Value> = candidates
            .iter()
            .map(|tool| (name(tool).to_string(), tool.clone()))
            .collect();
        let mut preferred: Vec<Value> = vec![];
        {
            let mut seen: HashSet<String> = HashSet::new();
            for rec in &recommendations {
                for tool_name in rec["availableToolRefs"].as_array().unwrap().iter() {
                    let tool_name = tool_name.as_str().unwrap();
                    if seen.insert(tool_name.to_string())
                        && let Some(tool) = by_name.get(tool_name)
                    {
                        preferred.push(tool.clone());
                    }
                }
            }
        }
        let selected: Vec<Value> = if page_id.is_some() {
            candidates.into_iter().skip(offset).take(3).collect()
        } else if !preferred.is_empty() || !recommendations.is_empty() {
            preferred.into_iter().take(3).collect()
        } else if !words.is_empty() {
            self.registry.search(&query, candidates, 3)
        } else {
            vec![]
        };
        let matches: Vec<Value> = selected
            .iter()
            .map(|tool| {
                json!({"name":tool["name"],"description":tool["description"],"parameters":tool["parameters"],"openai_name":name(tool).replace('.',"_")})
            })
            .collect();
        let covered: HashSet<_> = tools
            .iter()
            .filter(|t| ids().any(|id| is_page_tool(t, id)))
            .map(name)
            .collect();
        let required: Vec<Value> = if page_id.is_some() {
            selected_pages
                .iter()
                .flat_map(|p| p["tools"].as_array().unwrap().iter())
                .map(|t| t["name"].clone())
                .filter(|n| !matches.iter().any(|m| &m["name"] == n))
                .collect()
        } else {
            vec![]
        };
        let count = pages.len();
        let links: Vec<_> = pages.iter().map(|p| p["link"].clone()).collect();
        let mut data = json!({"version":1,"pages":pages,"matches":matches,"pageLinks":links,"uncataloguedTools":tools.iter().filter(|t|!covered.contains(name(t))).map(|t|json!({"name":t["name"]})).collect::<Vec<_>>(),"schemaLookupRequired":required});
        if !words.is_empty() {
            data["recommendations"] = json!(recommendations);
        }
        while !data["matches"].as_array().unwrap().is_empty()
            && crate::contracts::bounded_json::JsonGraph::from_value(&data)
                .stringify()
                .unwrap()
                .encode_utf16()
                .count()
                > 10_000
        {
            let removed = data["matches"].as_array_mut().unwrap().pop().unwrap();
            data["schemaLookupRequired"]
                .as_array_mut()
                .unwrap()
                .push(removed["name"].clone());
        }
        json!({"ok":true,"message":if count>0{format!("{count} Jait page(s). Use pageId for details and tools.search for schemas. Use directTools on the indicated server only.")}else{"No matching Jait capability. Try a broader query or omit it to inspect all pages.".into()},"data":data})
    }
}
