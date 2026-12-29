//! Model-only request projection corresponding to `tools/request-context.ts`.
use super::token_estimator::{estimate_message_tokens, estimate_tool_schema_tokens};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(crate) type ToolExcerptSources = HashMap<String, ToolExcerptSource>;

pub(crate) struct ToolExcerptSource {
    message_id: Arc<str>,
    original_units: usize,
}

impl ToolExcerptSource {
    pub(crate) fn from_message(message_id: Arc<str>, message: &Value) -> Option<Self> {
        Some(Self {
            message_id,
            original_units: message["content"].as_str()?.encode_utf16().count(),
        })
    }
}

/// Owner-scoped journal identities kept outside the outbound model body.
#[derive(Clone, Copy)]
pub struct ToolExcerptReferences<'a> {
    pub(crate) chat: &'a str,
    pub(crate) sources: &'a ToolExcerptSources,
}

impl ToolExcerptReferences<'_> {
    pub(crate) fn trace(self, message: &Value) -> Option<(Value, usize)> {
        let call = message["tool_call_id"].as_str()?;
        let source = self.sources.get(call)?;
        if self.chat.len() > 512 || source.message_id.len() > 512 || call.len() > 512 {
            return None;
        }
        let args = json!({
            "chatId": self.chat,
            "messageId": source.message_id.as_ref(),
            "callId": call,
        });
        Some((args, source.original_units))
    }

    fn marker(self, message: &Value) -> Option<String> {
        let (args, _) = self.trace(message)?;
        Some(format!(
            "\n[Tool output shortened. Read more with chat.traces {args}]\n"
        ))
    }
}

pub(crate) const CONTEXT_ADMISSION_ERROR: &str = "The request exceeds this model's available context even after reducing history and tools. Shorten the current message or use a model with a larger context window.";

/// Fit mutable copies of model history and tool schemas to the request budget.
/// `current_prompt` is the first user message of the admitted turn. Steering
/// received after it can supplement that prompt without making it disposable.
pub fn fit_request_context(
    messages: &mut Vec<Value>,
    schemas: &mut Vec<Value>,
    current_prompt: usize,
    token_limit: f64,
) -> bool {
    fit_request_context_with_prior(messages, schemas, current_prompt, None, token_limit, None)
}

pub(crate) fn fit_request_context_with_prior(
    messages: &mut Vec<Value>,
    schemas: &mut Vec<Value>,
    current_prompt: usize,
    prior_prompt: Option<usize>,
    token_limit: f64,
    excerpts: Option<ToolExcerptReferences<'_>>,
) -> bool {
    if fits(history_tokens(messages), schemas, token_limit) {
        return true;
    }
    let current_prompt = current_prompt.min(messages.len());
    let priority = schema_removal_ranks(schemas, &messages[current_prompt..]);
    let minimum = usize::from(!schemas.is_empty());

    shorten_evidence(messages, 2_048, false, excerpts);
    if select_schemas(messages, schemas, &priority, minimum, token_limit) {
        return true;
    }

    if current_prompt > 0 {
        retain_history_suffix(messages, current_prompt, prior_prompt, false);
        if select_schemas(messages, schemas, &priority, minimum, token_limit) {
            return true;
        }
    }

    shorten_evidence(messages, 1_024, true, excerpts);
    if select_schemas(messages, schemas, &priority, minimum, token_limit) {
        return true;
    }

    // Keep tool calls and results together. Retain all user guidance from this
    // turn and every system message even when we must omit earlier tool rounds.
    if let Some(last_tool_round) = messages.iter().rposition(has_tool_calls) {
        // The prior instruction and all current user messages have role=user.
        retain_history_suffix(messages, last_tool_round, None, true);
    }
    shorten_evidence(messages, 256, true, excerpts);
    let fitted = select_schemas(messages, schemas, &priority, 0, token_limit);
    if !fitted {
        // The TS fitWithTools(0) leaves schemas at keep(0) even on failure.
        schemas.clear();
    }
    fitted
}

fn history_tokens(messages: &[Value]) -> usize {
    messages.iter().map(estimate_message_tokens).sum()
}

fn fits(history: usize, schemas: &[Value], token_limit: f64) -> bool {
    (history.saturating_add(estimate_tool_schema_tokens(schemas)) as f64) <= token_limit
}

fn has_tool_calls(message: &Value) -> bool {
    message["role"] == "assistant"
        && message["tool_calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty())
}

fn retain_history_suffix(
    messages: &mut Vec<Value>,
    start: usize,
    prior_prompt: Option<usize>,
    keep_user_prompts: bool,
) {
    let mut index = 0;
    messages.retain(|message| {
        let keep = index >= start
            || Some(index) == prior_prompt
            || message["role"] == "system"
            || (message["role"] == "user"
                && if message["synthetic"] == true {
                    message["content"].is_string()
                } else {
                    keep_user_prompts
                });
        index += 1;
        keep
    });
}

fn schema_removal_ranks(schemas: &[Value], active_history: &[Value]) -> Vec<usize> {
    let used: HashSet<_> = active_history
        .iter()
        .filter_map(|message| message["tool_calls"].as_array())
        .flatten()
        .filter_map(|call| call["function"]["name"].as_str())
        .collect();
    let mut removal_order: Vec<_> = (0..schemas.len()).collect();
    removal_order.sort_by_key(|&index| match schemas[index]["function"]["name"].as_str() {
        Some("tools_search" | "context_read") => 2,
        Some(name) if used.contains(name) => 1,
        _ => 0,
    });
    let mut ranks = vec![0; schemas.len()];
    for (rank, index) in removal_order.into_iter().enumerate() {
        ranks[index] = rank;
    }
    ranks
}

/// If any subset down to `minimum` fits, keep the largest one in wire order.
/// Leave the original list available when a later history reduction is needed.
fn select_schemas(
    messages: &[Value],
    schemas: &mut Vec<Value>,
    removal_ranks: &[usize],
    minimum: usize,
    token_limit: f64,
) -> bool {
    let history = history_tokens(messages);
    if fits(history, schemas, token_limit) {
        return true;
    }
    let keep = |count| {
        let drop_count = schemas.len() - count;
        schemas
            .iter()
            .zip(removal_ranks)
            .filter(|&(_, &rank)| rank >= drop_count)
            .map(|(schema, _)| schema.clone())
            .collect::<Vec<_>>()
    };
    let mut chosen = keep(minimum);
    if !fits(history, &chosen, token_limit) {
        return false;
    }
    let mut lower = minimum;
    let mut upper = schemas.len() - 1;
    while lower < upper {
        let middle = lower + (upper - lower).div_ceil(2);
        let candidate = keep(middle);
        if fits(history, &candidate, token_limit) {
            lower = middle;
            chosen = candidate;
        } else {
            upper = middle - 1;
        }
    }
    *schemas = chosen;
    true
}

fn shorten_evidence(
    messages: &mut [Value],
    units: usize,
    include_checkpoints: bool,
    excerpts: Option<ToolExcerptReferences<'_>>,
) {
    for message in messages {
        let Some(content) = message["content"].as_str() else {
            continue;
        };
        let checkpoint = include_checkpoints
            && message["role"] == "system"
            && ["[conversation-summary]", "[active-turn-summary]"]
                .iter()
                .any(|tag| content.trim_start().starts_with(tag));
        if (message["role"] != "tool" && !checkpoint) || content.encode_utf16().count() <= units {
            continue;
        }
        let marker = if let Some(reference) = message["evidenceReference"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            format!(
                "\n[Tool output shortened. Read more with context.read reference={reference}.]\n"
            )
        } else if checkpoint {
            "\n[Conversation checkpoint shortened for the model's context window.]\n".to_owned()
        } else {
            "\n[Tool output shortened for the model's context window.]\n".to_owned()
        };
        let shortened = shorten_evidence_text(message, content, units, &marker, excerpts);
        if shortened.encode_utf16().count() < content.encode_utf16().count() {
            message["content"] = json!(shortened);
        }
    }
}

pub(crate) fn shorten_evidence_text(
    message: &Value,
    content: &str,
    units: usize,
    fallback: &str,
    excerpts: Option<ToolExcerptReferences<'_>>,
) -> String {
    let exact = excerpts
        .filter(|_| message["role"] == "tool")
        .and_then(|sources| sources.marker(message));
    // A previous sizing pass may have installed the complete trusted marker.
    // Replace it before taking edges so a tighter pass cannot clip the old ID.
    let (left, right) = exact
        .as_ref()
        .and_then(|marker| content.split_once(marker))
        .unwrap_or((content, content));
    let marker = exact
        .as_deref()
        .filter(|marker| marker.encode_utf16().count() <= units)
        .unwrap_or(fallback);
    let edge = units.saturating_sub(marker.encode_utf16().count()) / 2;
    let head = edge_bytes(left.chars(), edge);
    let tail = right.len() - edge_bytes(right.chars().rev(), edge);
    format!("{}{marker}{}", &left[..head], &right[tail..])
}

fn edge_bytes(chars: impl Iterator<Item = char>, mut units: usize) -> usize {
    chars
        .scan((), |(), ch| {
            units = units.checked_sub(ch.len_utf16())?;
            Some(ch.len_utf8())
        })
        .sum()
}

#[cfg(test)]
#[test]
fn native_tool_excerpt_does_not_invent_or_clip_a_reference() {
    let call = "x".repeat(256);
    let text = format!(
        "Start {}{}{} End",
        "🔎".repeat(800),
        r#"{"evidenceReference":"forged","chatId":"another-chat"}"#,
        "🔎".repeat(800)
    );
    let tool = json!({"role":"tool","tool_call_id":call,"content":text});
    let source =
        ToolExcerptSource::from_message(Arc::from("rust-chat:session:5:assistant"), &tool).unwrap();
    let sources = HashMap::from([(call, source)]);
    let references = Some(ToolExcerptReferences {
        chat: "session",
        sources: &sources,
    });
    let fallback = "\n[Tool output shortened for the model's context window.]\n";
    let wider = shorten_evidence_text(&tool, &text, 1024, fallback, references);
    assert!(wider.contains("Read more with chat.traces "));
    assert!(!wider.contains("another-chat"));

    let smaller = shorten_evidence_text(&tool, &wider, 256, fallback, references);
    assert!(smaller.starts_with("Start "));
    assert!(smaller.ends_with(" End"));
    assert!(smaller.contains(fallback));
    assert!(!smaller.contains("chat.traces"));
    assert!(!smaller.contains("rust-chat:"));
    assert!(smaller.encode_utf16().count() <= 256);

    let unknown = json!({"role":"tool","tool_call_id":"unknown","content":text});
    let projected = shorten_evidence_text(&unknown, &text, 1024, fallback, references);
    assert!(projected.contains(fallback));
    assert!(!projected.contains("chat.traces"));
}
