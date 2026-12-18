//! Model-only request projection corresponding to `tools/request-context.ts`.
use super::token_estimator::{estimate_message_tokens, estimate_tool_schema_tokens};
use serde_json::{Value, json};
use std::collections::HashSet;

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
    if fits(history_tokens(messages), schemas, token_limit) {
        return true;
    }
    let current_prompt = current_prompt.min(messages.len());
    let priority = schema_removal_ranks(schemas, &messages[current_prompt..]);
    let minimum = usize::from(!schemas.is_empty());

    shorten_evidence(messages, 2_048, false);
    if select_schemas(messages, schemas, &priority, minimum, token_limit) {
        return true;
    }

    if current_prompt > 0 {
        retain_history_suffix(messages, current_prompt, false);
        if select_schemas(messages, schemas, &priority, minimum, token_limit) {
            return true;
        }
    }

    shorten_evidence(messages, 1_024, true);
    if select_schemas(messages, schemas, &priority, minimum, token_limit) {
        return true;
    }

    // Keep tool calls and results together. Retain all user guidance from this
    // turn and every system message even when we must omit earlier tool rounds.
    if let Some(last_tool_round) = messages.iter().rposition(has_tool_calls) {
        // If older turns were removed above, every remaining user belongs to
        // this turn. With current_prompt == 0 they were already in its suffix.
        retain_history_suffix(messages, last_tool_round, true);
    }
    shorten_evidence(messages, 256, true);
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

fn retain_history_suffix(messages: &mut Vec<Value>, start: usize, keep_user_prompts: bool) {
    let mut index = 0;
    messages.retain(|message| {
        let keep = index >= start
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

fn shorten_evidence(messages: &mut [Value], units: usize, include_checkpoints: bool) {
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
        let edge = units.saturating_sub(marker.encode_utf16().count()) / 2;
        let head = edge_bytes(content.chars(), edge);
        let tail = content.len() - edge_bytes(content.chars().rev(), edge);
        let shortened = format!("{}{marker}{}", &content[..head], &content[tail..]);
        if shortened.encode_utf16().count() < content.encode_utf16().count() {
            message["content"] = json!(shortened);
        }
    }
}

fn edge_bytes(chars: impl Iterator<Item = char>, mut units: usize) -> usize {
    chars
        .scan((), |(), ch| {
            units = units.checked_sub(ch.len_utf16())?;
            Some(ch.len_utf8())
        })
        .sum()
}
