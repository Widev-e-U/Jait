//! Fit one ephemeral OpenAI request without rewriting durable chat events.
//! Keep complete tool exchanges, trusted instructions and the user's request.
//! Tokens use the shared UTF-16 estimator, including the tool-schema overhead.
use super::RequestPromptPositions;
use crate::tools::{
    request_context::{ToolExcerptReferences, shorten_evidence_text},
    token_estimator::{estimate_message_tokens, estimate_tokens, schema_cost, schema_total},
};
use serde_json::Value;
use std::collections::HashSet;

pub(super) const TOO_LARGE: &str = "The request exceeds this model's available context even after reducing history and tools. Shorten the request or select a model with a larger context window.";

fn name(tool: &Value) -> &str {
    tool["function"]["name"].as_str().unwrap_or_default()
}
fn messages_cost(messages: &[Value]) -> usize {
    messages
        .iter()
        .map(|message| {
            let reasoning = if message.get("thinking").is_none() {
                message["reasoning_content"]
                    .as_str()
                    .map_or(0, estimate_tokens)
            } else {
                0
            };
            estimate_message_tokens(message) + reasoning
        })
        .sum()
}
pub(super) fn estimate(body: &Value) -> usize {
    let messages = body["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let raw = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(schema_cost)
        .sum();
    messages_cost(messages) + schema_total(raw)
}

fn checkpoint(message: &Value) -> bool {
    message["role"] == "system"
        && message["content"].as_str().is_some_and(|s| {
            let s = crate::text::js_trim(s);
            s.starts_with("[conversation-summary]") || s.starts_with("[active-turn-summary]")
        })
}
fn shorten(
    messages: &mut [Value],
    limit: usize,
    include_summaries: bool,
    excerpts: Option<ToolExcerptReferences<'_>>,
) {
    for message in messages {
        let summary = include_summaries && checkpoint(message);
        if message["role"] != "tool" && !summary {
            continue;
        }
        let Some(text) = message["content"].as_str() else {
            continue;
        };
        if text.len() <= limit || text.encode_utf16().count() <= limit {
            continue;
        }
        let reference = message["evidenceReference"].as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        });
        let marker = if let Some(id) = reference {
            format!("\n[Tool output shortened. Read more with context.read reference={id}.]\n")
        } else if summary {
            "\n[Conversation checkpoint shortened for the model's context window.]\n".to_owned()
        } else {
            "\n[Tool output shortened for the model's context window.]\n".to_owned()
        };
        message["content"] = Value::String(shorten_evidence_text(
            message, text, limit, &marker, excerpts,
        ));
    }
}

// Stable priority and original presentation order. Tally each schema once
// instead of serializing hundreds of candidate lists during budget checks.
struct Schemas {
    ranked: Vec<(usize, usize)>,
    all: usize,
}
impl Schemas {
    fn new(tools: &[Value], messages: &[Value], start: usize) -> Self {
        let recent = messages[start..]
            .iter()
            .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
            .map(name)
            .collect::<HashSet<_>>();
        let mut ranked = tools
            .iter()
            .enumerate()
            .map(|(i, t)| (i, schema_cost(t)))
            .collect::<Vec<_>>();
        ranked.sort_by_key(|(i, _)| match name(&tools[*i]) {
            "tools_search" | "context_read" => 2,
            n if recent.contains(n) => 1,
            _ => 0,
        });
        let all = schema_total(ranked.iter().map(|(_, n)| *n).sum());
        Self { ranked, all }
    }
    fn count(&self, messages: &[Value], budget: usize, minimum: usize) -> Option<usize> {
        let available = budget.checked_sub(messages_cost(messages))?;
        if self.all <= available {
            return Some(self.ranked.len());
        }
        let mut total = 0;
        let mut count = 0;
        for (_, cost) in self.ranked.iter().rev() {
            total += cost;
            if schema_total(total) > available {
                break;
            }
            count += 1;
        }
        (count >= minimum).then_some(count)
    }
}

fn choose(
    messages: &mut Vec<Value>,
    tools: &[Value],
    budget: usize,
    prompts: &mut RequestPromptPositions,
    synthetic: bool,
    excerpts: Option<ToolExcerptReferences<'_>>,
) -> Option<(Schemas, usize)> {
    // Steering also has role=user on the wire. Only search up to the admitted
    // prompt, including when a synthetic turn resumes an earlier task.
    let synthetic_index = synthetic.then_some(prompts.current);
    let ordinary = |i: usize, m: &Value| {
        m["role"] == "user" && Some(i) != synthetic_index && m["synthetic"] != true
    };
    let current = messages[..=prompts.current]
        .iter()
        .enumerate()
        .rfind(|(i, m)| ordinary(*i, m))
        .map_or(0, |(i, _)| i);
    let schemas = Schemas::new(tools, messages, current);
    let minimum = usize::from(!tools.is_empty());
    shorten(messages, 2048, false, excerpts);
    if let Some(count) = schemas.count(messages, budget, minimum) {
        return Some((schemas, count));
    }
    if current > 0 {
        // "Continue" alone does not identify the task. Retain the previous
        // substantive instruction in its original role when dropping history.
        use crate::tools::agent_loop::{conversation_text, substantive_text};
        let task = messages[..=current]
            .iter()
            .enumerate()
            .rfind(|(i, m)| ordinary(*i, m) && substantive_text(&conversation_text(&m["content"])))
            .map(|(i, _)| i);
        let prior = prompts.prior;
        retain(messages, prompts, |i, m| {
            i >= current
                || Some(i) == task
                || Some(i) == prior
                || matches!(m["role"].as_str(), Some("system" | "developer"))
                || (m["role"] == "user" && !ordinary(i, m) && m["content"].is_string())
        });
        if let Some(count) = schemas.count(messages, budget, minimum) {
            return Some((schemas, count));
        }
    }
    shorten(messages, 1024, true, excerpts);
    if let Some(count) = schemas.count(messages, budget, minimum) {
        return Some((schemas, count));
    }
    if let Some(last) = messages.iter().rposition(|m| {
        m["role"] == "assistant" && m["tool_calls"].as_array().is_some_and(|a| !a.is_empty())
    }) {
        retain(messages, prompts, |index, m| {
            index >= last || matches!(m["role"].as_str(), Some("system" | "developer" | "user"))
        });
    }
    shorten(messages, 256, true, excerpts);
    schemas
        .count(messages, budget, 0)
        .map(|count| (schemas, count))
}

// Keep the provider's second budget pass aligned with the projected history.
fn retain(
    messages: &mut Vec<Value>,
    prompts: &mut RequestPromptPositions,
    keep: impl Fn(usize, &Value) -> bool,
) {
    let original = *prompts;
    let mut index = 0;
    messages.retain(|message| {
        let retained = keep(index, message);
        if !retained {
            if index < original.current {
                prompts.current -= 1;
            }
            if let Some(prior) = original.prior
                && index < prior
                && let Some(projected) = &mut prompts.prior
            {
                *projected -= 1;
            }
        }
        index += 1;
        retained
    });
}

pub(super) fn fit(
    body: &mut Value,
    budget: usize,
    mut prompts: RequestPromptPositions,
    synthetic: bool,
    excerpts: Option<ToolExcerptReferences<'_>>,
) -> Option<RequestPromptPositions> {
    let messages = body["messages"].as_array()?;
    messages.get(prompts.current)?;
    if let Some(prior) = prompts.prior
        && (prior >= prompts.current || messages[prior]["role"] != "user")
    {
        return None;
    }
    if estimate(body) <= budget {
        return Some(prompts);
    }
    let fields = body.as_object_mut()?;
    let tools = fields
        .remove("tools")
        .and_then(|v| match v {
            Value::Array(a) => Some(a),
            _ => None,
        })
        .unwrap_or_default();
    let messages = fields.get_mut("messages")?.as_array_mut()?;
    let (schemas, count) = choose(messages, &tools, budget, &mut prompts, synthetic, excerpts)?;
    if count != 0 {
        let mut keep = vec![false; tools.len()];
        for (i, _) in schemas.ranked.into_iter().rev().take(count) {
            keep[i] = true;
        }
        fields.insert(
            "tools".into(),
            Value::Array(
                tools
                    .into_iter()
                    .zip(keep)
                    .filter_map(|(v, t)| t.then_some(v))
                    .collect(),
            ),
        );
    }
    Some(prompts)
}
