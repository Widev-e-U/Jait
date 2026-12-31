//! Owned tool registration, bounded discovery and audited dispatch. Scope and
//! consent belong to the outer executor. Ports never discover credentials or
//! activate tools. Local futures preserve the existing lossless validator input.
use super::tool_names::is_tool_disabled;
use super::{
    catalog,
    core_io::HostError,
    memory_tools::MemoryToolResult,
    validate::{ToolInput, ValidationException, validate_tool_input},
};
use crate::{contracts::bounded_json::Utf16Text, services::calendar::truthy};
use futures_util::future::LocalBoxFuture;
use icu_collator::{Collator, options::CollatorOptions};
use serde_json::{Value, json, value::RawValue};
use std::{
    borrow::Cow,
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
pub const MCP_EXPOSED_CORE_TOOL_NAMES: &[&str] = &[
    "todo",
    "jait.todos",
    "jait.terminal",
    "user.ask",
    "user.notify",
    "tools.list",
    "tools.search",
    "tools.execute",
    "jait.catalog",
    "jait.link",
];
pub type RegistryResult = MemoryToolResult;
pub type AuditPort = Rc<dyn Fn(&str) -> Result<(), HostError>>;
pub type IdGenerator = Rc<dyn Fn() -> String>;
#[derive(Clone)]
pub struct RegistryContext<C> {
    pub fields: Value,
    pub capabilities: C,
}
pub type ExecutePort<C> = Rc<
    dyn for<'a> Fn(
        &'a Value,
        &'a mut ToolInput,
        &'a RegistryContext<C>,
    ) -> LocalBoxFuture<'a, Result<RegistryResult, HostError>>,
>;
pub struct RegisteredTool<C> {
    pub definition: Value,
    pub execute: ExecutePort<C>,
}
pub(super) fn matches_utcp_owner(definition: &Value, user: Option<&str>) -> bool {
    let metadata = &definition["sourceMetadata"];
    metadata["kind"] == "utcp" && user.is_some_and(|id| !id.is_empty() && metadata["ownerId"] == id)
}

impl<C> RegisteredTool<C> {
    pub(super) fn matches_utcp_owner(&self, user: Option<&str>) -> bool {
        matches_utcp_owner(&self.definition, user)
    }
}

pub struct RankedToolMatch<C> {
    pub tool: Rc<RegisteredTool<C>>,
    pub score: Cell<f64>,
    pub matched_terms: Vec<String>,
}
impl<C> RankedToolMatch<C> {
    pub fn value(&self) -> Value {
        json!({"tool":self.tool.definition,"score":number(self.score.get()),"matchedTerms":self.matched_terms})
    }
}
pub enum RankOutcome<C> {
    Unchanged,
    Ranked(Vec<Rc<RankedToolMatch<C>>>),
}
pub trait RegistryRanker<C> {
    fn enabled(&self, keys: Option<&Value>) -> bool;
    fn rank<'a>(
        &'a self,
        keys: Option<&'a Value>,
        query: Utf16Text,
        candidates: Vec<Rc<RankedToolMatch<C>>>,
    ) -> LocalBoxFuture<'a, Result<RankOutcome<C>, HostError>>;
}
#[derive(Default)]
pub struct SearchOptions<C> {
    pub candidates: Option<Vec<Rc<RegisteredTool<C>>>>,
    pub disabled_tools: HashSet<String>,
    pub limit: Option<f64>,
}
impl<C> Clone for SearchOptions<C> {
    fn clone(&self) -> Self {
        Self {
            candidates: self.candidates.clone(),
            disabled_tools: self.disabled_tools.clone(),
            limit: self.limit,
        }
    }
}
#[derive(Debug)]
pub enum RegistryError {
    Host(HostError),
    Validation(ValidationException),
}
impl From<HostError> for RegistryError {
    fn from(e: HostError) -> Self {
        Self::Host(e)
    }
}
fn number(n: f64) -> Value {
    if n.is_finite() {
        serde_json::from_str(ryu_js::Buffer::new().format(n)).expect("finite score")
    } else {
        Value::Null
    }
}
fn field<'a>(v: &'a Value, key: &str, default: &'a str) -> &'a str {
    v[key].as_str().unwrap_or(default)
}
fn nonnull<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key).filter(|v| !v.is_null())
}
fn source_metadata(v: &Value) -> Value {
    if let Some(m) = v.get("sourceMetadata").filter(|v| truthy(v)) {
        return m.clone();
    }
    let source = field(v, "source", "");
    if let Some(id) = source.strip_prefix("plugin:") {
        json!({"kind":"plugin","pluginId":id,"pluginDisplayName":id})
    } else if source == "mcp" {
        json!({"kind":"mcp"})
    } else {
        json!({"kind":"builtin"})
    }
}
pub(crate) fn external(v: &Value) -> bool {
    field(v, "source", "").starts_with("plugin:") || v["source"] == "mcp" || v["tier"] == "external"
}
fn risk(v: &Value) -> &'static str {
    if external(v) {
        return "high";
    }
    match field(v, "name", "") {
        "file.read" | "file.list" | "file.stat" | "surfaces.list" | "network.scan" => "low",
        "file.write" | "file.patch" | "terminal.execution" | "terminal.run" | "terminal.stream"
        | "thread.control" => "medium",
        "os.install" | "gateway.redeploy" => "high",
        _ => match field(v, "category", "") {
            "filesystem" | "meta" | "memory" => "low",
            "terminal" | "browser" | "web" | "screen" | "surfaces" | "agent" => "medium",
            _ => "high",
        },
    }
}
fn consent(v: &Value) -> &'static str {
    if external(v) {
        return "dangerous";
    }
    match field(v, "name", "") {
        "file.read" | "file.list" | "file.stat" | "surfaces.list" | "network.scan" => "none",
        "file.write" | "file.patch" | "terminal.execution" | "terminal.run" | "terminal.stream"
        | "thread.control" => "once",
        "os.install" | "gateway.redeploy" => "always",
        _ => match field(v, "category", "") {
            "filesystem" => {
                if v["risk"] == "high" {
                    "always"
                } else {
                    "once"
                }
            }
            "terminal" | "os" | "agent" | "gateway" | "scheduler" | "network" => {
                if v["risk"] == "low" { "once" } else { "always" }
            }
            "browser" | "web" | "screen" | "surfaces" => "once",
            _ => {
                if v["risk"] == "low" {
                    "none"
                } else {
                    "once"
                }
            }
        },
    }
}
pub fn normalize_tool_definition(tool: &Value) -> Value {
    let mut out = tool.clone();
    if nonnull(tool, "page").is_none() {
        let mut lookup = json!({"name":tool["name"],"category":nonnull(tool,"category").cloned().unwrap_or(json!("external"))});
        lookup.as_object_mut().unwrap().shift_remove("page");
        if let Some(p) = catalog::page_for(&lookup) {
            out["page"] = json!(p);
        } else {
            out.as_object_mut().unwrap().shift_remove("page");
        }
    }
    for (key, default) in [
        ("tier", "standard"),
        ("category", "external"),
        ("source", "builtin"),
    ] {
        if nonnull(tool, key).is_none() {
            out[key] = json!(default);
        }
    }
    out["sourceMetadata"] = source_metadata(tool);
    if nonnull(tool, "risk").is_none() {
        out["risk"] = json!(risk(&out));
    }
    if nonnull(tool, "defaultConsentLevel").is_none() {
        out["defaultConsentLevel"] = json!(consent(&out));
    }
    out
}
fn bounded_units(text: &str, max: usize) -> Utf16Text {
    let units = text.encode_utf16().collect::<Vec<_>>();
    if units.len() <= max {
        return Utf16Text(units);
    }
    let half = max / 2;
    Utf16Text(
        [
            units[..half].to_vec(),
            vec![32],
            units[units.len() - half..].to_vec(),
        ]
        .concat(),
    )
}
fn bounded(text: &str, max: usize) -> Cow<'_, str> {
    if text.len() <= max {
        // The UTF-8 byte length bounds the UTF-16 code unit length.
        Cow::Borrowed(text)
    } else {
        Cow::Owned(String::from_utf16_lossy(&bounded_units(text, max).0))
    }
}
fn normalize(text: &str) -> String {
    let mut cased = String::new();
    let mut previous = ' ';
    for c in text.chars() {
        if (previous.is_ascii_lowercase() || previous.is_ascii_digit()) && c.is_ascii_uppercase() {
            cased.push(' ');
        }
        cased.push(c);
        previous = c;
    }
    let lower = cased.to_lowercase();
    lower
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
const STOP: &[&str] = &[
    "a", "an", "and", "can", "could", "do", "for", "from", "i", "in", "me", "my", "of", "on",
    "please", "the", "to", "use", "want", "with", "you",
];
fn tokens(text: &str) -> Vec<String> {
    normalize(text)
        .split(' ')
        .filter(|s| s.len() > 1 && !STOP.contains(s))
        .map(str::to_owned)
        .collect()
}
fn terms(text: &str, max: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut items = tokens(text)
        .into_iter()
        .filter(|s| seen.insert(s.clone()))
        .collect::<Vec<_>>();
    if items.len() > max {
        let tail = items.split_off(items.len() - max / 2);
        items.truncate(max / 2);
        items.extend(tail);
    }
    items
}
fn synonyms(term: &str) -> &'static [&'static str] {
    match term {
        "app" => &["application", "web", "preview"],
        "ask" => &["question", "clarify", "choice", "decision"],
        "conversation" => &["chat", "session", "history", "message"],
        "deploy" => &["release", "publish", "redeploy"],
        "machine" => &["host", "server", "remote", "ssh"],
        "open" | "show" => {
            if term == "open" {
                &["show", "view", "preview", "display"]
            } else {
                &["open", "view", "preview", "display"]
            }
        }
        "previous" => &["prior", "history", "session", "chat"],
        "remember" => &["memory", "preference", "recall"],
        "site" => &["web", "browser", "preview", "application"],
        _ => &[],
    }
}
fn dice(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    if a.len() < 3 || b.len() < 3 || a.len() > 32 || b.len() > 32 {
        return 0.0;
    }
    if 2.0 * ((a.len().min(b.len()) - 1) as f64) / ((a.len() + b.len() - 2) as f64) < 0.72 {
        return 0.0;
    }
    let mut pairs = HashMap::new();
    for pair in a.as_bytes().windows(2) {
        *pairs.entry(pair).or_insert(0usize) += 1;
    }
    let mut overlap = 0;
    for pair in b.as_bytes().windows(2) {
        if let Some(n) = pairs.get_mut(pair)
            && *n > 0
        {
            overlap += 1;
            *n -= 1;
        }
    }
    2.0 * (overlap as f64) / ((a.len() + b.len() - 2) as f64)
}
const FUZZY_THRESHOLD: f64 = 0.72;

fn fuzzy<'a>(
    term: &'a str,
    tokens: &HashSet<String>,
    cache: &mut HashMap<&'a str, HashMap<String, f64>>,
    cached_count: &mut usize,
) -> f64 {
    let scores = cache.entry(term).or_default();
    let mut best: f64 = 0.0;
    for token in tokens {
        // Even a perfect overlap of the shorter word's pairs cannot reach the
        // threshold when the lengths differ too much.
        let pairs = term.len().min(token.len()).saturating_sub(1);
        let total = (term.len() + token.len()).saturating_sub(2);
        if total == 0 || 2.0 * pairs as f64 / (total as f64) < FUZZY_THRESHOLD {
            continue;
        }
        let score = scores.get(token.as_str()).copied().unwrap_or_else(|| {
            let score = dice(term, token);
            if *cached_count < 8192 {
                scores.insert(token.clone(), score);
                *cached_count += 1;
            }
            score
        });
        best = best.max(score);
    }
    best
}
fn slice<T: Clone>(items: &[T], end: Option<f64>, truthy_limit: bool) -> Vec<T> {
    let Some(n) = end.filter(|n| !truthy_limit || (*n != 0.0 && !n.is_nan())) else {
        return items.to_vec();
    };
    let n = if n.is_nan() { 0.0 } else { n.trunc() };
    let end = if n < 0.0 {
        (items.len() as f64 + n).max(0.0)
    } else {
        n.min(items.len() as f64)
    } as usize;
    items[..end].to_vec()
}
fn fail(message: impl Into<String>) -> RegistryResult {
    RegistryResult {
        ok: json!(false),
        message: Utf16Text::from(message.into()),
        data: None,
        change_fields: None,
    }
}
pub struct ToolRegistry<C> {
    tools: Vec<Rc<RegisteredTool<C>>>,
    compatibility_tools: Vec<Rc<RegisteredTool<C>>>,
    ids: IdGenerator,
}
impl<C: Clone> ToolRegistry<C> {
    pub fn new(ids: IdGenerator) -> Self {
        Self {
            tools: vec![],
            compatibility_tools: vec![],
            ids,
        }
    }
    /// Old clients can execute these definitions; discovery exposes only canonical tools.
    pub fn register_compatibility(&mut self, tool: Value, execute: ExecutePort<C>) {
        let definition = normalize_tool_definition(&tool);
        let name = definition["name"].as_str().expect("typed tool name");
        self.tools.retain(|t| t.definition["name"] != name);
        let slot = self
            .compatibility_tools
            .iter()
            .position(|t| t.definition["name"] == name);
        let tool = Rc::new(RegisteredTool {
            definition,
            execute,
        });
        if let Some(i) = slot {
            self.compatibility_tools[i] = tool;
        } else {
            self.compatibility_tools.push(tool);
        }
    }
    pub fn register(&mut self, tool: Value, execute: ExecutePort<C>) {
        let definition = normalize_tool_definition(&tool);
        let name = definition["name"].as_str().expect("typed tool name");
        self.compatibility_tools
            .retain(|t| t.definition["name"] != name);
        let slot = self.tools.iter().position(|t| t.definition["name"] == name);
        let t = Rc::new(RegisteredTool {
            definition,
            execute,
        });
        if let Some(i) = slot {
            self.tools[i] = t;
        } else {
            self.tools.push(t);
        }
    }
    pub fn unregister(&mut self, name: &str) -> bool {
        if let Some(i) = self.tools.iter().position(|t| t.definition["name"] == name) {
            self.tools.remove(i);
            true
        } else if let Some(i) = self
            .compatibility_tools
            .iter()
            .position(|t| t.definition["name"] == name)
        {
            self.compatibility_tools.remove(i);
            true
        } else {
            false
        }
    }
    pub fn register_plugin_tools(
        &mut self,
        plugin: &crate::plugins::contracts::PluginDescriptor,
        tools: Vec<(Value, ExecutePort<C>)>,
    ) {
        let source_metadata = crate::plugins::contracts::build_plugin_tool_source_metadata(plugin);
        for (mut t, execute) in tools {
            t["source"] = json!(format!("plugin:{}", plugin.id));
            t["sourceMetadata"] = source_metadata.clone();
            self.register(t, execute);
        }
    }
    pub fn get(&self, name: &str) -> Option<Rc<RegisteredTool<C>>> {
        self.tools
            .iter()
            .chain(self.compatibility_tools.iter())
            .find(|t| t.definition["name"] == name)
            .cloned()
    }
    pub fn list(&self) -> Vec<Rc<RegisteredTool<C>>> {
        self.tools.clone()
    }
    pub fn list_names(&self) -> Vec<String> {
        self.tools
            .iter()
            .map(|t| field(&t.definition, "name", "").to_owned())
            .collect()
    }
    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    pub fn list_by_tier(&self, tier: &str) -> Vec<Rc<RegisteredTool<C>>> {
        self.tools
            .iter()
            .filter(|t| t.definition["tier"] == tier)
            .cloned()
            .collect()
    }
    pub fn list_by_category(&self, category: &str) -> Vec<Rc<RegisteredTool<C>>> {
        self.tools
            .iter()
            .filter(|t| t.definition["category"] == category)
            .cloned()
            .collect()
    }
    pub fn rank_search(
        &self,
        query: &str,
        options: &SearchOptions<C>,
    ) -> Vec<Rc<RankedToolMatch<C>>> {
        let search = bounded(query, 8192);
        let original = terms(&search, 64);
        if original.is_empty() {
            return vec![];
        }
        let normalized = normalize(&search);
        let mut matches = vec![];
        let mut cache = HashMap::new();
        let mut cached_count = 0;
        for tool in options.candidates.as_ref().unwrap_or(&self.tools) {
            let d = &tool.definition;
            if is_tool_disabled(field(d, "name", ""), &options.disabled_tools) {
                continue;
            }
            let name: HashSet<_> = tokens(field(d, "name", "")).into_iter().collect();
            let mut metadata = [
                d.get("displayName"),
                d.get("category"),
                d.get("tier"),
                if d["sourceMetadata"]["kind"] == "mcp" {
                    d["sourceMetadata"].get("serverName")
                } else {
                    None
                },
            ]
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
            for key in ["aliases", "capabilities"] {
                metadata.extend(
                    d["discovery"][key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str),
                );
            }
            let metadata = metadata
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let meta_tokens: HashSet<_> =
                terms(&bounded(&metadata, 16384), 256).into_iter().collect();
            let mut descriptions = vec![field(d, "description", "")];
            descriptions.extend(
                d["discovery"]["examples"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            );
            let description = descriptions.join(" ");
            let description = bounded(&description, 16384);
            let desc_tokens: HashSet<_> = terms(&description, 256).into_iter().collect();
            let corpus = normalize(&bounded(
                &format!("{} {metadata} {description}", field(d, "name", "")),
                16384,
            ));
            let mut score = d["discovery"]["priority"].as_f64().unwrap_or(0.0);
            let mut matched = vec![];
            for original in &original {
                let mut best: f64 = 0.0;
                for (index, term) in std::iter::once(original.as_str())
                    .chain(synonyms(original).iter().copied())
                    .enumerate()
                {
                    let weight = if index == 0 { 1.0 } else { 0.55 };
                    let s = if name.contains(term) {
                        24.0
                    } else if meta_tokens.contains(term) {
                        14.0
                    } else if desc_tokens.contains(term) {
                        7.0
                    } else if corpus.contains(term) {
                        4.0
                    } else {
                        let v = fuzzy(term, &name, &mut cache, &mut cached_count)
                            .max(fuzzy(term, &meta_tokens, &mut cache, &mut cached_count))
                            .max(fuzzy(term, &desc_tokens, &mut cache, &mut cached_count));
                        if v >= FUZZY_THRESHOLD { v * 3.0 } else { 0.0 }
                    };
                    best = best.max(s * weight);
                }
                if best > 0.0 {
                    score += best;
                    matched.push(original.clone());
                }
            }
            if matched.is_empty() {
                continue;
            }
            score += (matched.len() as f64 / original.len() as f64) * 12.0;
            if normalized.len() > 2 && corpus.contains(&normalized) {
                score += 30.0;
            }
            matches.push(Rc::new(RankedToolMatch {
                tool: tool.clone(),
                score: Cell::new(score),
                matched_terms: matched,
            }));
        }
        let collator = Collator::try_new(Default::default(), CollatorOptions::default())
            .expect("compiled collation");
        matches.sort_by(|a, b| {
            b.score.get().total_cmp(&a.score.get()).then_with(|| {
                collator.compare(
                    field(&a.tool.definition, "name", ""),
                    field(&b.tool.definition, "name", ""),
                )
            })
        });
        slice(&matches, options.limit, true)
    }
    pub async fn rank_search_with_system_one(
        &self,
        query: &str,
        options: &SearchOptions<C>,
        keys: Option<&Value>,
        ranker: &dyn RegistryRanker<C>,
    ) -> Result<Vec<Rc<RankedToolMatch<C>>>, HostError> {
        let mut all = options.clone();
        all.limit = None;
        let fallback = self.rank_search(query, &all);
        let limited = slice(&fallback, options.limit, true);
        if !ranker.enabled(keys) {
            return Ok(limited);
        }
        let mut candidates = fallback.iter().take(48).cloned().collect::<Vec<_>>();
        let known = candidates
            .iter()
            .map(|m| field(&m.tool.definition, "name", "").to_owned())
            .collect::<HashSet<_>>();
        for tool in options.candidates.as_ref().unwrap_or(&self.tools) {
            let name = field(&tool.definition, "name", "");
            if !known.contains(name) && !is_tool_disabled(name, &options.disabled_tools) {
                candidates.push(Rc::new(RankedToolMatch {
                    tool: tool.clone(),
                    score: Cell::new(0.0),
                    matched_terms: vec![],
                }));
            }
        }
        candidates.truncate(48);
        match ranker
            .rank(keys, bounded_units(query, 8192), candidates)
            .await?
        {
            RankOutcome::Unchanged => Ok(limited),
            RankOutcome::Ranked(ranked) => Ok(slice(&ranked, options.limit, false)),
        }
    }
    pub fn search(&self, query: &str, options: &SearchOptions<C>) -> Vec<Rc<RegisteredTool<C>>> {
        self.rank_search(query, options)
            .into_iter()
            .map(|m| m.tool.clone())
            .collect()
    }
    pub fn select_for_llm(
        &self,
        query: &str,
        disabled: HashSet<String>,
        limit: f64,
    ) -> Vec<Rc<RegisteredTool<C>>> {
        self.search(
            query,
            &SearchOptions {
                candidates: Some(
                    self.tools
                        .iter()
                        .filter(|t| {
                            t.definition["tier"] != "core" && t.definition["source"] != "utcp"
                        })
                        .cloned()
                        .collect(),
                ),
                disabled_tools: disabled,
                limit: Some(limit),
            },
        )
    }
    pub fn list_for_mcp(&self, disabled: &HashSet<String>) -> Vec<Rc<RegisteredTool<C>>> {
        self.discovery_candidates(disabled, true, None)
    }

    pub(crate) fn discovery_candidates(
        &self,
        disabled: &HashSet<String>,
        mcp: bool,
        user_id: Option<&str>,
    ) -> Vec<Rc<RegisteredTool<C>>> {
        self.tools
            .iter()
            .filter(|t| {
                let d = &t.definition;
                let name = field(d, "name", "");
                let source = match &d["source"] {
                    Value::String(s) => s.as_str(),
                    _ => "builtin",
                };
                if is_tool_disabled(name, disabled) {
                    return false;
                }
                if source == "utcp" {
                    return t.matches_utcp_owner(user_id);
                }
                !mcp || source == "mcp"
                    || source.starts_with("plugin:")
                    || MCP_EXPOSED_CORE_TOOL_NAMES.contains(&name)
                    || (source == "builtin" && d["tier"] != "core")
            })
            .cloned()
            .collect()
    }
    pub fn list_for_llm(&self, disabled: &HashSet<String>) -> Vec<Rc<RegisteredTool<C>>> {
        self.tools
            .iter()
            .filter(|t| {
                t.definition["tier"] == "core"
                    && !field(&t.definition, "name", "").starts_with("os.")
                    && !is_tool_disabled(field(&t.definition, "name", ""), disabled)
            })
            .cloned()
            .collect()
    }
    pub fn list_info(&self) -> Vec<Value> {
        self.tools
            .iter()
            .map(|t| {
                let d = &t.definition;
                let mut out = json!({});
                for key in [
                    "name",
                    "displayName",
                    "description",
                    "tier",
                    "category",
                    "source",
                    "sourceMetadata",
                    "risk",
                    "defaultConsentLevel",
                    "discovery",
                ] {
                    if let Some(v) = d.get(key) {
                        out[key] = v.clone();
                    }
                }
                out["parameterCount"] = json!(
                    d["parameters"]["properties"]
                        .as_object()
                        .map_or(0, |v| v.len())
                );
                out
            })
            .collect()
    }
    pub fn list_info_filtered(&self, disabled: &HashSet<String>) -> Vec<Value> {
        self.list_info()
            .into_iter()
            .filter(|t| !is_tool_disabled(field(t, "name", ""), disabled))
            .collect()
    }
    pub fn is_executable(&self, name: &str, disabled: &HashSet<String>) -> bool {
        self.has(name) && !is_tool_disabled(name, disabled)
    }
    fn audit(
        &self,
        audit: Option<&AuditPort>,
        base: Value,
        input: &ToolInput,
        output: Option<String>,
    ) -> Result<(), HostError> {
        if let Some(audit) = audit {
            let mut fields: serde_json::Map<String, Value> = base.as_object().unwrap().clone();
            fields.insert("inputs".into(), Value::Null);
            if output.is_some() {
                fields.insert("outputs".into(), Value::Null);
            }
            let mut map = std::collections::BTreeMap::new();
            for (k, v) in fields {
                map.insert(
                    k,
                    RawValue::from_string(v.to_string()).expect("JSON audit field"),
                );
            }
            map.insert(
                "inputs".into(),
                RawValue::from_string(input.stringify()).expect("validated input wire"),
            );
            if let Some(output) = output {
                map.insert(
                    "outputs".into(),
                    RawValue::from_string(output).expect("JSON audit output"),
                );
            }
            audit(&serde_json::to_string(&map).expect("audit JSON"))?;
        }
        Ok(())
    }
    pub async fn execute(
        &self,
        name: &str,
        input: &mut ToolInput,
        context: &RegistryContext<C>,
        audit: Option<&AuditPort>,
    ) -> Result<RegistryResult, RegistryError> {
        let Some(tool) = self.get(name) else {
            return Ok(fail(format!("Unknown tool: {name}")));
        };
        // Snapshot before schema coercion. Only the audit path uses the copy.
        let audit_input = audit.and_then(|_| {
            if tool.definition["source"] == "utcp" || name.starts_with("utcp.") {
                Some(redacted_input(input))
            } else if name == "browser.type" {
                super::browser_tools::password_preview(name, &input.value())
                    .map(|visible| ToolInput::new(&visible))
            } else {
                None
            }
        });
        let action = context
            .fields
            .get("actionId")
            .filter(|v| truthy(v))
            .cloned()
            .unwrap_or_else(|| json!((self.ids)()));
        // A remote schema must never coerce approved arguments into another
        // payload. Reject malformed schemas here without contacting the peer.
        let source = &tool.definition["source"];
        let parameters = &tool.definition["parameters"];
        let validation = if source == "utcp" {
            // Object clones share mutable nodes. Validate a separate wire copy
            // so even nested coercions cannot overwrite the caller's input.
            let wire = input.stringify();
            let Ok(mut candidate) = ToolInput::parse(&wire) else {
                return Ok(fail("Unsupported UTCP input"));
            };
            let Ok(valid) = validate_tool_input(parameters, &mut candidate) else {
                return Ok(fail("Unsupported UTCP input schema"));
            };
            if candidate.stringify() != wire {
                return Ok(fail("UTCP arguments must match the reviewed input types"));
            }
            valid
        } else {
            let reviewed = (source == "mcp").then(|| input.value());
            let valid = match validate_tool_input(parameters, input) {
                Ok(valid) => valid,
                Err(_) if reviewed.is_some() => return Ok(fail("Unsupported MCP input schema")),
                Err(error) => return Err(RegistryError::Validation(error)),
            };
            if reviewed.is_some_and(|approved| approved != input.value()) {
                return Ok(fail("MCP arguments must match the reviewed input types"));
            }
            valid
        };
        let base = |kind: &str, status: &str, action_id: Value, parent: Option<&Value>| {
            let mut b =
                json!({"actionId":action_id,"actionType":kind,"toolName":name,"status":status});
            if let Some(v) = context.fields.get("sessionId") {
                b["sessionId"] = v.clone();
            }
            if let Some(p) = parent {
                b["parentActionId"] = p.clone();
            }
            b
        };
        if !validation.valid {
            let mut message = "Input validation failed: "
                .encode_utf16()
                .collect::<Vec<_>>();
            for (i, error) in validation.errors.iter().enumerate() {
                if i > 0 {
                    message.extend([59, 32]);
                }
                message.extend(&error.0);
            }
            self.audit(
                audit,
                base("tool.validation_error", "failed", action, None),
                audit_input.as_ref().unwrap_or(input),
                Some(
                    serde_json::to_string(&json_errors(&validation.errors))
                        .expect("validation JSON"),
                ),
            )?;
            return Ok(RegistryResult {
                ok: json!(false),
                message: Utf16Text(message),
                data: None,
                change_fields: None,
            });
        }
        self.audit(
            audit,
            base("tool.execute", "executing", action.clone(), None),
            audit_input.as_ref().unwrap_or(input),
            None,
        )?;
        let mut ctx = context.clone();
        ctx.fields["actionId"] = action.clone();
        let result = async {
            let mut result = (tool.execute)(&tool.definition, input, &ctx).await?;
            if let Some(page) = tool.definition["page"].as_str() {
                let attach = match &result.data {
                    None => true,
                    Some(Value::Object(d)) => !d.get("pageLinks").is_some_and(Value::is_array),
                    _ => false,
                };
                if attach {
                    let p = &catalog::source_data()["pages"][page];
                    let data = result.data.get_or_insert_with(|| json!({}));
                    data["pageLinks"] =
                        json!([{"pageId":page,"title":p["title"],"href":p["path"]}]);
                }
            }
            if audit.is_some() {
                // TS audit outputs: result data on success, {message, data} on failure.
                let output = if truthy(&result.ok) {
                    result.data.as_ref().map(Value::to_string)
                } else {
                    Some(
                        json!({"message": String::from_utf16_lossy(&result.message.0), "data": result.data.clone().unwrap_or(Value::Null)})
                            .to_string(),
                    )
                };
                self.audit(
                    audit,
                    base(
                        "tool.result",
                        if truthy(&result.ok) {
                            "completed"
                        } else {
                            "failed"
                        },
                        json!((self.ids)()),
                        Some(&action),
                    ),
                    audit_input.as_ref().unwrap_or(input),
                    output,
                )?;
            }
            Ok::<_, HostError>(result)
        }
        .await;
        match result {
            Ok(v) => Ok(v),
            Err(e) => {
                let message = match e {
                    HostError::Error(s) => s,
                    HostError::Thrown(v) => crate::services::calendar::js_text(&v),
                };
                if audit.is_some() {
                    self.audit(
                        audit,
                        base("tool.error", "failed", json!((self.ids)()), Some(&action)),
                        audit_input.as_ref().unwrap_or(input),
                        Some(json!({"error":message}).to_string()),
                    )?;
                }
                Ok(fail(message))
            }
        }
    }
}
#[derive(serde::Serialize)]
struct Errors<'a> {
    errors: &'a [Utf16Text],
}
fn json_errors(errors: &[Utf16Text]) -> Errors<'_> {
    Errors { errors }
}

// Match tools/input-redaction.ts, including header arrays and identifier keys.
// Keep the vault's compact proxy-authorization spelling private at every boundary.
#[cfg(test)]
mod input_redaction_tests;

pub(crate) fn utcp_input_field(key: &str, headers: bool) -> (String, bool) {
    use regex::Regex;
    use std::sync::LazyLock;
    static CAMEL: LazyLock<Regex> = LazyLock::new(|| Regex::new("([a-z])([A-Z])").unwrap());
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        "(?:^|_)(?:authorization|proxy_?authorization|auth|api_?key|access_?token|refresh_?token|id_?token|client_?secret|password|secret|token|cookie|auth_?token)$"
    ).unwrap()
    });
    let normalized = CAMEL
        .replace_all(key, "${1}_$2")
        .to_lowercase()
        .replace('-', "_");
    let sensitive_header = headers
        && !normalized.ends_with("_id")
        && normalized.split('_').any(|word| {
            matches!(
                word,
                "auth" | "authorization" | "token" | "key" | "secret" | "cookie"
            )
        });
    let sensitive = SECRET.is_match(&normalized) || sensitive_header;
    (normalized, sensitive)
}

fn redacted_input(input: &ToolInput) -> ToolInput {
    fn redact(value: &mut Value, depth: usize, headers: bool) {
        if depth > 32 {
            *value = json!("[redacted]");
            return;
        }
        match value {
            Value::Array(items) => {
                for item in items {
                    redact(item, depth + 1, headers);
                }
            }
            Value::Object(fields) => {
                for (key, item) in fields {
                    let (normalized, sensitive) = utcp_input_field(key, headers);
                    if sensitive {
                        *item = json!("[redacted]");
                    } else {
                        redact(item, depth + 1, normalized == "headers");
                    }
                }
            }
            _ => {}
        }
    }
    let mut copy = input.value();
    redact(&mut copy, 0, false);
    ToolInput::new(&copy)
}

#[test]
fn utcp_audit_redacts_nested_inputs_without_mutating_execution() {
    let original = json!({"clientSecret":"fixture", "headers":[{"X-Secret-ID":"id", "X-Auth-Value":"fixture", "Authorization":"fixture"}],"args":[{"apiKey":"fixture", "jobId":1}]});
    let input = ToolInput::new(&original);
    let safe = redacted_input(&input).value();
    assert_eq!(
        safe,
        json!({"clientSecret":"[redacted]", "headers":[{"X-Secret-ID":"id", "X-Auth-Value":"[redacted]", "Authorization":"[redacted]"}],"args":[{"apiKey":"[redacted]", "jobId":1}]})
    );
    assert_eq!(input.value(), original);
}

#[tokio::test]
async fn password_entry_redacts_the_audit_without_changing_execution() {
    let mut registry = ToolRegistry::new(Rc::new(|| "fill".into()));
    registry.register(
        json!({"name":"browser.type","source":"builtin","parameters":{"type":"object","properties":{
            "selector":{"type":"string"},"password":{"type":"string"}
        }}}),
        Rc::new(|_, input, _| {
            assert_eq!(input.value()["password"], "fixture-secret");
            Box::pin(async {
                Ok(RegistryResult {
                    ok: json!(true),
                    message: "done".into(),
                    data: None,
                    change_fields: None,
                })
            })
        }),
    );
    let context = RegistryContext {
        fields: json!({}),
        capabilities: (),
    };
    let mut input = ToolInput::new(&json!({"selector":"#login","password":"fixture-secret"}));
    let seen = Rc::new(Cell::new(false));
    let captured = seen.clone();
    let audit: AuditPort = Rc::new(move |record| {
        let event: Value = serde_json::from_str(record).unwrap();
        assert!(!record.contains("fixture-secret"));
        assert_eq!(event["inputs"]["password"], "[redacted]");
        assert_eq!(event["inputs"]["selector"], "#login");
        captured.set(true);
        Ok(())
    });
    let result = registry
        .execute("browser.type", &mut input, &context, Some(&audit))
        .await
        .unwrap();
    assert_eq!(result.ok, true);
    assert!(seen.get());
}

#[tokio::test]
async fn utcp_intake_preserves_reviewed_arguments() {
    let context = RegistryContext {
        fields: json!({}),
        capabilities: (),
    };
    let schema = json!({"type":"object","properties":{
        "count":{"type":"integer"},
        "options":{"type":"object","properties":{"enabled":{"type":"boolean"}}}
    }});
    let typed = json!({"count":2,"options":{"enabled":true}});
    let mut registry = ToolRegistry::new(Rc::new(|| "test".into()));
    let calls = Rc::new(Cell::new(0));
    for source in ["utcp", "mcp", "builtin"] {
        let seen = calls.clone();
        let expected = typed.clone();
        registry.register(
            json!({"name":source,"source":source,"parameters":schema}),
            Rc::new(move |_, input, _| {
                assert_eq!(input.value(), expected);
                seen.set(seen.get() + 1);
                Box::pin(async {
                    Ok(RegistryResult {
                        ok: json!(true),
                        message: "done".into(),
                        data: None,
                        change_fields: None,
                    })
                })
            }),
        );
    }
    for (source, value, message) in [
        (
            "utcp",
            json!({"count":"2"}),
            "UTCP arguments must match the reviewed input types",
        ),
        (
            "utcp",
            json!({"options":{"enabled":"true"}}),
            "UTCP arguments must match the reviewed input types",
        ),
        (
            "mcp",
            json!({"count":"2"}),
            "MCP arguments must match the reviewed input types",
        ),
    ] {
        let mut input = ToolInput::new(&value);
        let before = input.stringify();
        let result = registry
            .execute(source, &mut input, &context, None)
            .await
            .unwrap();
        assert_eq!(result.ok, false);
        assert_eq!(String::from_utf16_lossy(&result.message.0), message);
        if source == "utcp" {
            assert_eq!(input.stringify(), before);
        }
    }
    for source in ["utcp", "mcp"] {
        let name = format!("invalid.{source}");
        registry.register(
            json!({"name":name,"source":source,"parameters":{}}),
            Rc::new(|_, _, _| panic!("malformed schema reached handler")),
        );
        let mut input = ToolInput::new(&typed);
        let result = registry
            .execute(&name, &mut input, &context, None)
            .await
            .unwrap();
        assert_eq!(result.ok, false);
        assert_eq!(
            String::from_utf16_lossy(&result.message.0),
            format!("Unsupported {} input schema", source.to_uppercase())
        );
    }
    assert_eq!(calls.get(), 0);
    for (source, value) in [
        ("utcp", typed.clone()),
        ("builtin", json!({"count":"2","options":{"enabled":"true"}})),
    ] {
        let mut input = ToolInput::new(&value);
        let result = registry
            .execute(source, &mut input, &context, None)
            .await
            .unwrap();
        assert_eq!(result.ok, true);
        assert_eq!(input.value(), typed);
    }
    assert_eq!(calls.get(), 2);
}
