//! Bind each web call to its destination and credentials, even when the
//! chat mode skips approval. Fetch and search share one pinned HTTP transport.
mod transport;

use crate::{
    db::worker::DatabaseWorker,
    security::{
        consent_executor::{
            ActionReviewer, ExecutionOrigin, ReviewedAction, ToolDelegate, ToolExecutionContext,
            ToolResult,
        },
        ssrf_guard::SsrfGuard,
    },
    services::{jait_models::parse_jait_backend_instances, users::UserService},
    tools::{
        browser_tools::{BrowserTools, definition},
        core_jait::JaitPort,
        validate::{ToolInput, validate_tool_input},
    },
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

fn refuse(why: &str) -> ToolResult {
    ToolResult::message(false, why)
}

fn safe_endpoint(raw: &str) -> Option<url::Url> {
    if raw.len() > 4096 || raw.chars().any(|c| c.is_control()) {
        return None;
    }
    let url = SsrfGuard::default().validate(raw).ok()?;
    (url.username().is_empty() && url.password().is_none() && url.fragment().is_none())
        .then_some(url)
}
fn fetch_target(args: &Value) -> Option<url::Url> {
    let url = safe_endpoint(args["url"].as_str()?)?;
    if args.get("ignoreTlsErrors").is_some()
        || args.get("headers").is_some_and(|headers| {
            headers.as_object().is_none_or(|fields| {
                fields.len() > 16
                    || fields.iter().any(|(key, value)| {
                        !matches!(
                            key.to_ascii_lowercase().as_str(),
                            "accept"
                                | "accept-language"
                                | "content-type"
                                | "user-agent"
                                | "if-none-match"
                                | "if-modified-since"
                                | "range"
                        ) || value
                            .as_str()
                            .is_none_or(|v| v.len() > 1024 || v.chars().any(char::is_control))
                    })
            })
        })
    {
        return None;
    }
    let method = args["method"].as_str().unwrap_or("GET");
    if let Some(body) = args.get("body")
        && (matches!(method, "GET" | "HEAD") || body.as_str().is_none_or(|v| v.len() > 4096))
    {
        return None;
    }
    if args
        .get("maxBytes")
        .is_some_and(|v| v.as_u64().is_none_or(|n| !(1..=5_000_000).contains(&n)))
        || args
            .get("timeoutMs")
            .is_some_and(|v| v.as_u64().is_none_or(|n| !(1..=60_000).contains(&n)))
    {
        return None;
    }
    Some(url)
}

pub(crate) fn workflow_allows(name: &str, args: &Value) -> bool {
    let Some(fields) = args.as_object() else {
        return false;
    };
    match name {
        "web.search" => {
            fields
                .keys()
                .all(|k| matches!(k.as_str(), "query" | "provider" | "limit"))
                && args["query"]
                    .as_str()
                    .is_some_and(|q| !q.trim().is_empty() && q.encode_utf16().count() <= 1000)
        }
        "web.fetch" => {
            fields
                .keys()
                .all(|k| matches!(k.as_str(), "url" | "method" | "maxBytes"))
                && args
                    .get("method")
                    .is_none_or(|v| v.as_str().is_some_and(|m| m.eq_ignore_ascii_case("GET")))
                && args["url"]
                    .as_str()
                    .is_some_and(|v| v.encode_utf16().count() <= 4000)
                && fetch_target(args).is_some()
        }
        _ => false,
    }
}

// Order mirrors the gateway's auto search policy. A credential for an
// OpenRouter endpoint must never go to Perplexity's first-party endpoint.
const SOURCES: [(&str, &str, &str); 7] = [
    ("brave", "BRAVE_API_KEY", "https://api.search.brave.com"),
    (
        "perplexity",
        "PERPLEXITY_API_KEY",
        "https://api.perplexity.ai",
    ),
    ("openai", "OPENAI_API_KEY", "https://api.openai.com/v1"),
    (
        "perplexity",
        "OPENROUTER_API_KEY",
        "https://openrouter.ai/api/v1",
    ),
    ("grok", "XAI_API_KEY", "https://api.x.ai/v1"),
    (
        "gemini",
        "GEMINI_API_KEY",
        "https://generativelanguage.googleapis.com/v1beta",
    ),
    ("kimi", "MOONSHOT_API_KEY", "https://api.moonshot.ai/v1"),
];
struct Search {
    provider: &'static str,
    base: String,
    context: Value,
}
fn search(keys: &BTreeMap<String, String>, requested: &str) -> Option<Search> {
    let instances =
        parse_jait_backend_instances(keys.get("JAIT_BACKEND_INSTANCES").map(String::as_str));
    for (provider, key, default) in SOURCES {
        if requested != "auto" && requested != provider {
            continue;
        }
        let direct = keys.get(key).map(|s| s.trim()).filter(|s| !s.is_empty());
        let alternatives: &[&str] = match key {
            "PERPLEXITY_API_KEY" => &["perplexity"],
            "OPENROUTER_API_KEY" => &["openrouter"],
            "XAI_API_KEY" => &["grok"],
            "GEMINI_API_KEY" => &["gemini"],
            "MOONSHOT_API_KEY" => &["moonshot", "kimi"],
            _ => &[],
        };
        let instance = instances.iter().find(|i| {
            alternatives.contains(&i.backend.as_str())
                && i.api_key.as_deref().is_some_and(|s| !s.trim().is_empty())
        });
        let Some(token) = direct.or_else(|| instance?.api_key.as_deref()) else {
            continue;
        };
        let explicit = keys
            .get(&key.replace("_API_KEY", "_BASE_URL"))
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty());
        let mut base = if direct.is_none() {
            instance?.base_url.as_str()
        } else {
            explicit.unwrap_or(default)
        }
        .trim()
        .trim_end_matches('/');
        if provider == "gemini" {
            base = base.strip_suffix("/openai").unwrap_or(base);
        }
        let endpoint = safe_endpoint(base)?;
        if endpoint.scheme() != "https"
            || endpoint.query().is_some()
            || (provider == "brave" && base != default)
        {
            return None;
        }
        let mut context = json!({"apiKeys":{(provider):token}});
        context[format!("{provider}BaseUrl")] = json!(base);
        if key == "OPENROUTER_API_KEY" {
            context["perplexityModel"] = json!("perplexity/sonar-pro");
        }
        if provider == "openai"
            && let Some(model) = keys
                .get("OPENAI_WEB_SEARCH_MODEL")
                .filter(|s| !s.trim().is_empty())
        {
            context["openaiWebSearchModel"] = json!(model);
        }
        return Some(Search {
            provider,
            base: base.into(),
            context,
        });
    }
    None
}

struct BoundRequest {
    input: Value,
    target: url::Url,
    provider: Option<&'static str>,
    context: Value,
}
impl BoundRequest {
    fn stamp(&self) -> [u8; 32] {
        Sha256::digest(
            json!([
                self.input,
                self.target.as_str(),
                self.provider,
                self.context
            ])
            .to_string(),
        )
        .into()
    }
    fn preview(&self) -> serde_json::Map<String, Value> {
        let mut preview = self.input.as_object().cloned().unwrap_or_default();
        if let Some(provider) = self.provider {
            preview.insert("provider".into(), json!(provider));
            preview.insert("destination".into(), json!(self.target.as_str()));
            if let Some(model) = self.context.get("openaiWebSearchModel") {
                preview.insert("model".into(), model.clone());
            }
        }
        preview
    }
}

async fn inspect(
    database: &DatabaseWorker,
    name: &str,
    args: &Value,
    ctx: &ToolExecutionContext,
) -> Result<BoundRequest, ToolResult> {
    if ctx.user_id.is_empty()
        || ctx.session_id.is_empty()
        || ctx.session_id.starts_with("channel:")
        || !matches!(
            ctx.origin,
            ExecutionOrigin::Agent
                | ExecutionOrigin::Mcp
                | ExecutionOrigin::User
                | ExecutionOrigin::Workflow
        )
        || (ctx.origin == ExecutionOrigin::Workflow && !workflow_allows(name, args))
    {
        return Err(refuse("This request is outside the permitted web tools."));
    }
    let mut input = args.clone();
    if let Some(method) = args["method"].as_str() {
        input["method"] = json!(method.to_ascii_uppercase());
    }
    let Some(schema) = definition(name) else {
        return Err(refuse("Unknown web tool."));
    };
    if !validate_tool_input(schema, &mut ToolInput::new(&input)).is_ok_and(|v| v.valid) {
        return Err(refuse("Invalid web request."));
    }
    let owner = ctx.user_id.clone();
    let settings = database
        .run(move |db| Ok(UserService::new(db).get_settings(&owner)?))
        .await
        .map_err(|_| refuse("Cannot check web settings."))?;
    if crate::tools::tool_names::is_tool_disabled(
        name,
        &settings.disabled_tools.into_iter().collect(),
    ) {
        return Err(refuse("Web tool is disabled."));
    }
    if name == "web.fetch" {
        let target = fetch_target(&input)
            .ok_or_else(|| refuse("Use a public URL, safe request headers and verified TLS."))?;
        return Ok(BoundRequest {
            input,
            target,
            provider: None,
            context: Value::Null,
        });
    }
    if name != "web.search"
        || !workflow_allows(name, &input)
        || input
            .get("limit")
            .is_some_and(|v| v.as_u64().is_none_or(|n| !(1..=10).contains(&n)))
    {
        return Err(refuse("Check the web query, provider and result limit."));
    }
    let requested = input["provider"]
        .as_str()
        .unwrap_or("auto")
        .to_ascii_lowercase();
    let Some(chosen) = search(&settings.api_keys, &requested) else {
        return Err(refuse(
            "No matching web search provider with a public HTTPS endpoint is configured.",
        ));
    };
    let target =
        safe_endpoint(&chosen.base).ok_or_else(|| refuse("Invalid search destination."))?;
    input["provider"] = json!(chosen.provider);
    Ok(BoundRequest {
        input,
        target,
        provider: Some(chosen.provider),
        context: chosen.context,
    })
}

pub(super) fn reviewer(database: DatabaseWorker) -> ActionReviewer {
    Arc::new(move |name, args, ctx| {
        let db = database.clone();
        Box::pin(async move {
            let prepared = inspect(&db, name, args, ctx).await?;
            let stamp = prepared.stamp();
            let preview = prepared.preview();
            let summary = if let Some(provider) = prepared.provider {
                format!(
                    "Search using {provider} at {}",
                    prepared.target.origin().ascii_serialization()
                )
            } else {
                format!(
                    "Send {} to {}",
                    prepared.input["method"].as_str().unwrap_or("GET"),
                    prepared.target.origin().ascii_serialization()
                )
            };
            let (tool, original, owner, session, origin) = (
                name.to_owned(),
                args.clone(),
                ctx.user_id.clone(),
                ctx.session_id.clone(),
                ctx.origin,
            );
            let effect: ToolDelegate = Arc::new(move |name, args, ctx, _permit| {
                let exact = tool == name
                    && *args == original
                    && owner == ctx.user_id
                    && session == ctx.session_id
                    && origin == ctx.origin;
                let db = db.clone();
                Box::pin(async move {
                    let changed =
                        || refuse("Web destination or credentials changed during approval.");
                    if !exact {
                        return Ok(changed());
                    }
                    let Ok(bound) = inspect(&db, name, args, ctx).await else {
                        return Ok(changed());
                    };
                    if stamp != bound.stamp() {
                        return Ok(changed());
                    }
                    tokio::select! {
                        biased;
                        _=ctx.cancellation.wait_cancelled()=>Ok(refuse("Cancelled.")),
                        answer=tokio::time::timeout(Duration::from_secs(65),request(bound))=>Ok(answer.unwrap_or_else(|_|refuse("Web request timed out."))),
                    }
                })
            });
            Ok(ReviewedAction {
                summary,
                preview,
                effect,
            })
        })
    })
}

async fn request(bound: BoundRequest) -> ToolResult {
    let port: JaitPort<Value> = Arc::new(|_, _, _| Box::pin(async { Ok(None) }));
    let client = BrowserTools::new(port.clone(), port)
        .with_http(transport::pinned(bound.target, bound.provider.is_some()));
    let response = if let Some(provider) = bound.provider {
        let mut response = client.web_search(&bound.input, &bound.context).await;
        if let Some(key) = bound.context["apiKeys"][provider].as_str() {
            scrub(&mut response, key);
        }
        response
    } else {
        client.web_fetch(&bound.input, &Value::Null).await
    };
    ToolResult {
        ok: response["ok"].as_bool().unwrap_or(false),
        message: response["message"]
            .as_str()
            .unwrap_or("Web request failed.")
            .to_owned(),
        data: response.get("data").cloned(),
    }
}
fn scrub(value: &mut Value, key: &str) {
    if key.is_empty() {
        return;
    }
    match value {
        Value::String(s) => *s = s.replace(key, "[redacted]"),
        Value::Array(values) => values.iter_mut().for_each(|v| scrub(v, key)),
        Value::Object(fields) => fields.values_mut().for_each(|v| scrub(v, key)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_tools_web_workflow_cannot_send_bodies_headers_or_credentials() {
        for value in [
            json!({"url":"https://example.test/","method":"POST"}),
            json!({"url":"http://127.0.0.1/"}),
            json!({"url":"http://[::ffff:127.0.0.1]/"}),
            json!({"url":"https://example.test/","headers":{}}),
            json!({"url":"https://name@example.test/"}),
            json!({"url":"https://example.test/","body":"value"}),
            json!({"url":"https://example.test/","ignoreTlsErrors":true}),
        ] {
            assert!(!workflow_allows("web.fetch", &value), "{value}");
        }
        assert!(workflow_allows(
            "web.fetch",
            &json!({"url":"https://example.test/","maxBytes":5,"method":"get"})
        ));
        assert!(!workflow_allows(
            "web.search",
            &json!({"query":"x","projectRoot":"elsewhere"})
        ));
        assert!(!workflow_allows("web.search", &json!({"query":" "})));
        assert!(workflow_allows(
            "web.search",
            &json!({"query":"fixture","provider":"brave"})
        ));
    }
    #[test]
    fn plan_tools_web_picks_only_matching_credentials_and_never_uses_an_unknown_provider() {
        let mut keys = BTreeMap::from([("OPENROUTER_API_KEY".into(), "router".to_owned())]);
        let chosen = search(&keys, "auto").unwrap();
        assert_eq!(
            chosen.context["perplexityBaseUrl"],
            "https://openrouter.ai/api/v1"
        );
        assert_eq!(chosen.context["apiKeys"], json!({"perplexity":"router"}));
        keys.insert("OPENAI_API_KEY".into(), "first-party".into());
        assert_eq!(search(&keys, "auto").unwrap().provider, "openai");
        assert!(search(&keys, "unsupported").is_none());
        keys.insert("OPENAI_BASE_URL".into(), "http://127.0.0.1/v1".into());
        assert!(search(&keys, "openai").is_none());
        keys.insert("BRAVE_API_KEY".into(), "dedicated".into());
        let chosen = search(&keys, "auto").unwrap();
        assert_eq!(chosen.context["apiKeys"], json!({"brave":"dedicated"}));
        let mut response =
            json!({"ok":true,"message":"key dedicated","data":{"nested":["dedicated"]}});
        scrub(&mut response, "dedicated");
        assert!(!response.to_string().contains("dedicated"));
    }
}
