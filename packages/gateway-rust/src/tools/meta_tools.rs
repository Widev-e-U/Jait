//! On-demand discovery factories. Visibility, preview budgets and advertised
//! schemas follow the reference. Registration, consent and model ranking stay
//! in the registry and its explicit caller-provided ranker.
use super::{
    core_io::HostError,
    list_preview::{ellipsize_text, summarize_with_preview},
    memory_tools::MemoryToolResult,
    registry::{RegistryRanker, SearchOptions, ToolRegistry},
};
use crate::{contracts::bounded_json::Utf16Text, services::calendar::truthy};
use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

pub fn metadata() -> &'static Value {
    static DATA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("meta-tools-metadata.json")).expect("discovery metadata")
    });
    &DATA
}
pub(crate) fn list_metadata() -> &'static Value {
    // Categories come from the caller's visible tools, including integrations.
    // The reference enum cannot describe a live registry. Filtering happens
    // after the owner, visibility and disabled-tool checks in list_registered.
    static LIST: LazyLock<Value> = LazyLock::new(|| {
        let mut tool = metadata()[0].clone();
        tool["parameters"]["properties"]["category"] = json!({
            "type":"string", "minLength":1,
            "description":"Exact category returned by tools.list. Omit to see all available categories."
        });
        tool
    });
    &LIST
}
const MAX_QUERIES: usize = 8;
const MAX_QUERY_CHARS: usize = 512;
const MAX_BATCH_HITS: usize = 40;
const MAX_LIMIT: usize = 20;
const DEFAULT_LIMIT: usize = 3;

// Keep the reference metadata intact. All native registrations use this
// definition, including the provider's initial schema and the MCP catalog.
pub(crate) fn search_metadata() -> &'static Value {
    static SEARCH: LazyLock<Value> = LazyLock::new(|| {
        let mut tool = metadata()[1].clone();
        tool["description"] = json!(
            "Find deferred tools. Reuse tools already found. Use query for one capability or queries for several independent searches in one call. Batches return ranked names per query in results. Each tool definition appears once in matches."
        );
        // Some providers only accept a flat object schema. Check the choice
        // between query and queries in the handler as well as describing it.
        let params = &mut tool["parameters"];
        params["required"] = json!([]);
        let fields = &mut params["properties"];
        fields["limit"]["description"] =
            json!("Single query only. Defaults to 3 and is capped at 20.");
        fields["queries"] = json!({
            "type":"array", "minItems":1, "maxItems":MAX_QUERIES,
            "items":{"type":"string","minLength":1,"maxLength":MAX_QUERY_CHARS},
            "description":"Instead of query, supply 1–8 independent tool names or capability descriptions."
        });
        fields["limitPerQuery"] = json!({
            "type":"integer", "minimum":1, "maximum":MAX_LIMIT,
            "description":"Batch only. Defaults to 3 per query. Request at most 40 hits in total (queries × limitPerQuery)."
        });
        tool
    });
    &SEARCH
}

#[derive(Clone)]
pub struct DiscoveryMatch {
    pub tool: Value,
    pub score: f64,
    pub matched_terms: Vec<String>,
}
pub trait DiscoveryRegistry {
    fn list_for_mcp(&self) -> Vec<Value>;
    fn list(&self) -> Vec<Value> {
        self.list_info()
    }
    fn list_info(&self) -> Vec<Value>;
    fn rank<'a>(
        &'a self,
        query: &'a str,
        candidates: Option<Vec<Value>>,
        limit: f64,
        keys: Option<&'a Value>,
    ) -> LocalBoxFuture<'a, Result<Vec<DiscoveryMatch>, HostError>>;
}
pub struct NativeDiscovery<'a, C> {
    pub registry: &'a ToolRegistry<C>,
    pub ranker: &'a dyn RegistryRanker<C>,
}
impl<C: Clone> DiscoveryRegistry for NativeDiscovery<'_, C> {
    fn list_for_mcp(&self) -> Vec<Value> {
        self.registry
            .list_for_mcp(&HashSet::new())
            .iter()
            .map(|t| t.definition.clone())
            .collect()
    }
    fn list(&self) -> Vec<Value> {
        self.registry
            .list()
            .iter()
            .map(|t| t.definition.clone())
            .collect()
    }
    fn list_info(&self) -> Vec<Value> {
        self.registry.list_info()
    }
    fn rank<'a>(
        &'a self,
        query: &'a str,
        candidates: Option<Vec<Value>>,
        limit: f64,
        keys: Option<&'a Value>,
    ) -> LocalBoxFuture<'a, Result<Vec<DiscoveryMatch>, HostError>> {
        Box::pin(async move {
            let options = SearchOptions {
                candidates: candidates.map(|tools| {
                    tools
                        .iter()
                        .filter_map(|t| t["name"].as_str().and_then(|name| self.registry.get(name)))
                        .collect()
                }),
                limit: Some(limit),
                disabled_tools: HashSet::new(),
            };
            Ok(self
                .registry
                .rank_search_with_system_one(query, &options, keys, self.ranker)
                .await?
                .into_iter()
                .map(|m| DiscoveryMatch {
                    tool: m.tool.definition.clone(),
                    score: m.score.get(),
                    matched_terms: m.matched_terms.clone(),
                })
                .collect())
        })
    }
}
fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").into()
}
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn line(prefix: &str, description: &str) -> Utf16Text {
    Utf16Text([units(prefix), ellipsize_text(&units(description), None).0].concat())
}
fn result(message: Utf16Text, data: Value) -> MemoryToolResult {
    MemoryToolResult {
        ok: json!(true),
        message,
        data: Some(data),
        change_fields: None,
    }
}
pub fn list(registry: &dyn DiscoveryRegistry, input: &Value, context: &Value) -> MemoryToolResult {
    let visible = (context["requestedBy"] == "mcp-client").then(|| {
        registry
            .list_for_mcp()
            .iter()
            .map(|t| text(t, "name"))
            .collect::<HashSet<_>>()
    });
    format_list(registry.list_info(), visible, input)
}

pub(crate) fn list_registered<C: Clone>(
    registry: &ToolRegistry<C>,
    disabled: &HashSet<String>,
    input: &Value,
    mcp: bool,
    user_id: Option<&str>,
) -> MemoryToolResult {
    let visible = registry
        .discovery_candidates(disabled, mcp, user_id)
        .iter()
        .map(|tool| text(&tool.definition, "name"))
        .collect();
    format_list(registry.list_info_filtered(disabled), Some(visible), input)
}

fn format_list(
    tools: Vec<Value>,
    visible: Option<HashSet<String>>,
    input: &Value,
) -> MemoryToolResult {
    let tools = tools
        .into_iter()
        .filter(|t| {
            visible
                .as_ref()
                .is_none_or(|names| names.contains(&text(t, "name")))
        })
        .filter(|t| !truthy(&input["category"]) || t["category"] == input["category"])
        .collect::<Vec<_>>();
    let mut groups: Vec<(String, Vec<&Value>)> = vec![];
    for tool in &tools {
        let category = text(tool, "category");
        if let Some((_, items)) = groups.iter_mut().find(|(c, _)| c == &category) {
            items.push(tool);
        } else {
            groups.push((category, vec![tool]));
        }
    }
    let mut full = vec![];
    let mut previews = vec![];
    for (category, items) in &groups {
        let header = format!("## {category}");
        full.push(header.clone());
        previews.push(Utf16Text::from(header));
        for tool in items {
            let badge = match tool["tier"].as_str() {
                Some("core") => " [core]",
                Some("external") => " [external]",
                _ => "",
            };
            let prefix = format!("- **{}**{badge}: ", text(tool, "name"));
            let description = text(tool, "description");
            full.push(format!("{prefix}{description}"));
            previews.push(line(&prefix, &description));
        }
        full.push(String::new());
    }
    let summary = format!(
        "Found {} tool(s) across {} category/categories.",
        tools.len(),
        groups.len()
    );
    result(
        summarize_with_preview(&units(&summary), &previews, Some(60.0)),
        json!({"total":tools.len(),"categories":groups.iter().map(|(c,_)|c).collect::<Vec<_>>(),"catalogue":full.join("\n")}),
    )
}
struct SearchRequest<'a> {
    queries: Vec<&'a str>,
    limit: usize,
    batch: bool,
}

impl<'a> SearchRequest<'a> {
    fn parse(input: &'a Value) -> Result<Self, &'static str> {
        if input["queries"].is_null() {
            let query = input["query"]
                .as_str()
                .ok_or("Supply query for one search or queries for a batch.")?;
            if !input["limitPerQuery"].is_null() {
                return Err("Use limit with query. Use limitPerQuery with queries.");
            }
            // Preserve the single-query API, including its rounding and clamping.
            let limit = input["limit"]
                .as_f64()
                .unwrap_or(DEFAULT_LIMIT as f64)
                .floor()
                .clamp(1.0, MAX_LIMIT as f64) as usize;
            return Ok(Self {
                queries: vec![query],
                limit,
                batch: false,
            });
        }
        if !input["query"].is_null() || !input["limit"].is_null() {
            return Err("Choose query with limit or queries with limitPerQuery. Do not mix them.");
        }
        let items = input["queries"]
            .as_array()
            .filter(|items| (1..=MAX_QUERIES).contains(&items.len()))
            .ok_or("Supply 1–8 strings in queries. Split larger batches.")?;
        let mut queries = Vec::with_capacity(items.len());
        for item in items {
            let query = item
                .as_str()
                .filter(|s| {
                    s.chars().count() <= MAX_QUERY_CHARS && !crate::text::js_trim(s).is_empty()
                })
                .ok_or("Use nonblank strings of at most 512 characters in queries.")?;
            queries.push(query);
        }
        let limit = if input["limitPerQuery"].is_null() {
            DEFAULT_LIMIT
        } else {
            input["limitPerQuery"]
                .as_f64()
                .filter(|n| n.fract() == 0.0 && (1.0..=MAX_LIMIT as f64).contains(n))
                .ok_or("Set limitPerQuery to a whole number from 1 to 20.")? as usize
        };
        if queries.len() * limit > MAX_BATCH_HITS {
            return Err("Request at most 40 hits. Reduce limitPerQuery or split the batch.");
        }
        Ok(Self {
            queries,
            limit,
            batch: true,
        })
    }

    fn distinct(&self) -> impl Iterator<Item = &'a str> {
        let mut seen = HashSet::new();
        self.queries
            .iter()
            .copied()
            .filter(move |q| seen.insert(*q))
    }

    fn format(&self, ranked: &HashMap<&str, Vec<DiscoveryMatch>>) -> MemoryToolResult {
        if !self.batch {
            let query = self.queries[0];
            return format_search(query, &ranked[query]);
        }
        let mut results = Vec::new();
        let mut matches = Vec::new();
        let mut seen = HashSet::new();
        let mut previews = Vec::new();
        for &query in &self.queries {
            let mut names = Vec::new();
            for hit in ranked[query].iter().take(self.limit) {
                let Some(name) = hit.tool["name"].as_str() else {
                    continue;
                };
                names.push(name);
                if seen.insert(name) {
                    matches.push(match_schema(hit, rounded_score(hit.score)));
                }
            }
            let summary = if names.is_empty() {
                "No matches".to_owned()
            } else {
                names.join(", ")
            };
            previews.push(line("• ", &format!("{query} → {summary}")));
            results.push(json!({"query":query,"names":names}));
        }
        let mut summary = format!(
            "Found {} distinct {} across {} {}.",
            matches.len(),
            if matches.len() == 1 { "tool" } else { "tools" },
            results.len(),
            if results.len() == 1 {
                "search"
            } else {
                "searches"
            }
        );
        if matches.is_empty() {
            summary.push_str(" Try broader terms or use tools.list.");
        }
        // Keep the compact query map ahead of the potentially large schemas.
        // Chat activation still consumes only the shared matches list.
        result(
            summarize_with_preview(&units(&summary), &previews, None),
            json!({"results":results,"matches":matches}),
        )
    }
}

fn invalid_search(reason: &str) -> MemoryToolResult {
    MemoryToolResult {
        ok: json!(false),
        message: Utf16Text::from(reason.to_owned()),
        data: None,
        change_fields: None,
    }
}

pub async fn search(
    registry: &dyn DiscoveryRegistry,
    input: &Value,
    context: &Value,
) -> Result<MemoryToolResult, HostError> {
    let request = match SearchRequest::parse(input) {
        Ok(request) => request,
        Err(reason) => return Ok(invalid_search(reason)),
    };
    let candidates = if context["requestedBy"] == "mcp-client" {
        registry.list_for_mcp()
    } else {
        registry.list()
    };
    let queries = request.distinct().collect::<Vec<_>>();
    let mut ranked = HashMap::new();
    // The ranker takes ownership of its input. Move it on the last (or only) call.
    let sets = std::iter::repeat_n(candidates, queries.len());
    for (query, tools) in queries.into_iter().zip(sets) {
        let hits = registry
            .rank(
                query,
                Some(tools),
                request.limit as f64,
                context.get("apiKeys"),
            )
            .await?;
        ranked.insert(query, hits);
    }
    Ok(request.format(&ranked))
}

pub(crate) fn search_registered<C: Clone>(
    registry: &ToolRegistry<C>,
    disabled: &HashSet<String>,
    input: &Value,
    mcp: bool,
    user_id: Option<&str>,
) -> MemoryToolResult {
    let request = match SearchRequest::parse(input) {
        Ok(request) => request,
        Err(reason) => return invalid_search(reason),
    };
    let options = SearchOptions {
        candidates: Some(registry.discovery_candidates(disabled, mcp, user_id)),
        limit: Some(request.limit as f64),
        disabled_tools: disabled.clone(),
    };
    let mut ranked = HashMap::new();
    for query in request.distinct() {
        let hits = registry
            .rank_search(query, &options)
            .into_iter()
            .map(|matched| DiscoveryMatch {
                tool: matched.tool.definition.clone(),
                score: matched.score.get(),
                matched_terms: matched.matched_terms.clone(),
            })
            .collect();
        ranked.insert(query, hits);
    }
    request.format(&ranked)
}

fn rounded_score(score: f64) -> f64 {
    // Math.round chooses the greater integer at ties, including negatives.
    // Adding 0.5 first changes values just below a tie through f64 rounding.
    let n = score * 100.0;
    let lower = n.floor();
    (if n - lower < 0.5 { lower } else { lower + 1.0 }) / 100.0
}

fn match_schema(hit: &DiscoveryMatch, score: f64) -> Value {
    let tool = &hit.tool;
    let score = if score.is_finite() {
        serde_json::from_str::<Value>(ryu_js::Buffer::new().format(score))
            .expect("finite discovery score")
    } else {
        Value::Null
    };
    json!({
        "name": tool["name"],
        "openai_name": text(tool, "name").replace('.', "_"),
        "description": tool["description"],
        "tier": tool["tier"].as_str().unwrap_or("standard"),
        "category": tool["category"].as_str().unwrap_or("external"),
        "score": score,
        "matched_terms": hit.matched_terms,
        "parameters": tool["parameters"],
    })
}

fn format_search(query: &str, ranked: &[DiscoveryMatch]) -> MemoryToolResult {
    if ranked.is_empty() {
        return result(
            Utf16Text::from(format!(
                "No tools found matching \"{query}\". Try broader keywords or use tools.list to see all available tools."
            )),
            json!({"matches":[]}),
        );
    }
    let rounded = ranked
        .iter()
        .map(|m| rounded_score(m.score))
        .collect::<Vec<_>>();
    let schemas = ranked
        .iter()
        .zip(&rounded)
        .map(|(hit, &score)| match_schema(hit, score))
        .collect::<Vec<_>>();
    let summary = format!(
        "Found {} tool(s) matching \"{query}\". You can now call these tools directly.",
        ranked.len()
    );
    let previews = schemas
        .iter()
        .zip(&rounded)
        .map(|(s, score)| {
            let number = ryu_js::Buffer::new().format(*score).to_owned();
            line(
                &format!("• **{}** (score {number}): ", text(s, "name")),
                &text(s, "description"),
            )
        })
        .collect::<Vec<_>>();
    result(
        summarize_with_preview(&units(&summary), &previews, None),
        json!({"matches":schemas}),
    )
}

#[cfg(test)]
mod tests;
