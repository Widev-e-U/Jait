//! Durable compaction of complete chat turns for the gateway-owned model route.
use super::{
    chat_history_import::{MAX_SUMMARIZED_PROMPTS, valid_summary},
    chat_turn::{CompactionInput, GeneratedCheckpoint},
};
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::openai_stream::{OpenAiHttp, StreamFailure},
    services::context_budget::{bound_summary_input, compaction_plan, should_commit_compaction},
    tools::{
        agent_loop::{
            AgentMessage, build_compaction_prompt, build_structured_conversation_summary,
        },
        token_estimator::{compute_context_usage, estimate_message_tokens},
    },
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

pub(super) const INPUT_WINDOW_SHARE: f64 = 0.85;
const PRUNE_TARGET_RATIO: f64 = 0.45;
const CHECKPOINT_OUTPUT_TOKENS: u64 = 8192;
const CHECKPOINT_RETRY_TOKENS: u64 = 2048;

pub(super) fn schedule<'a>(
    http: &'a OpenAiHttp,
    input: CompactionInput<'a>,
    window: f64,
    scale: f64,
    system: &str,
    budget: &'a Value,
    cancellation: &'a ProcessCancellation,
) -> Option<BoxFuture<'a, Option<GeneratedCheckpoint>>> {
    let usage = compute_context_usage(input.messages, input.tools, window);
    let system_tokens = estimate_message_tokens(&json!({"role":"system", "content":system}));
    let before =
        (usage["total"].as_u64().unwrap_or_default() as f64 + system_tokens as f64) * scale;
    let plan = compaction_plan(
        &json!({"tokens":before, "contextWindow":window, "owner":"jait"}),
        budget,
    );
    if plan["action"] != "summary" {
        return None;
    }
    let target = (plan["targetWindow"].as_f64()? * PRUNE_TARGET_RATIO).floor();
    // The last real prompt and any contextual instructions immediately before
    // it always survive. Each older boundary is a persisted prompt ID.
    let current_start = input.messages[..input.current_prompt]
        .iter()
        .rposition(|message| message["role"] != "system")
        .map_or(0, |index| index + 1);
    let protected_tokens = input.messages[current_start..=input.current_prompt]
        .iter()
        .map(estimate_message_tokens)
        .sum::<usize>()
        + system_tokens;
    if protected_tokens as f64 * scale > window * INPUT_WINDOW_SHARE {
        return None;
    }
    let mut retained = before;
    let mut start = 0;
    let mut retained_id = None;
    let mut removed_prompts = 0u64;
    for (boundary, id) in input
        .prompts
        .iter()
        .map(|(index, id)| (*index, Some(id)))
        .chain(std::iter::once((current_start, None)))
    {
        retained -= input.messages[start..boundary]
            .iter()
            .map(estimate_message_tokens)
            .sum::<usize>() as f64
            * scale;
        start = boundary;
        retained_id = id.cloned();
        if removed_prompts > 0 && retained <= target {
            break;
        }
        if id.is_some() && boundary < current_start {
            removed_prompts += 1;
        }
    }
    let enough_savings = move |after| {
        should_commit_compaction(before, after, budget)
            || (before >= window * 0.85 && after < before)
    };
    if removed_prompts == 0 || !enough_savings(retained) {
        return None;
    }
    Some(Box::pin(async move {
        let previous = input.messages[..start].iter().rev().find_map(|message| {
            let content = message["content"].as_str()?;
            (message["role"] == "system" && valid_summary(content)).then_some(content)
        });
        let mut removed: Vec<AgentMessage> = input.messages[..start]
            .iter()
            .filter(|message| message["role"] != "system")
            .filter_map(|message| serde_json::from_value(message.clone()).ok())
            .collect();
        let historical = removed.len();
        if let Ok(prompt) = serde_json::from_value(input.messages[input.current_prompt].clone()) {
            removed.push(prompt);
        }
        let (system, prompt) = build_compaction_prompt(&removed, previous);
        let prompt = bound_summary_input(&prompt, window);
        let messages = [
            json!({"role":"system", "content":system}),
            json!({"role":"user", "content":prompt}),
        ];
        let used = compute_context_usage(&messages, &[], window)["total"].as_u64()?;
        let max_tokens = ((window * 0.90).floor() as u64)
            .saturating_sub(used)
            .min(CHECKPOINT_OUTPUT_TOKENS);
        let mut model_summary = None;
        if max_tokens >= 256 {
            let mut body = json!({"model":input.model, "messages":messages, "stream":false, "max_tokens":max_tokens});
            let mut response = http.complete_checkpoint(&body, cancellation).await;
            if max_tokens > CHECKPOINT_RETRY_TOKENS
                && matches!(
                    response,
                    Err(StreamFailure::Http {
                        status: 400 | 422,
                        ..
                    })
                )
            {
                body["max_tokens"] = json!(CHECKPOINT_RETRY_TOKENS);
                response = http.complete_checkpoint(&body, cancellation).await;
            }
            if let Ok(value) = response {
                let choice = &value["choices"][0];
                let content = choice["message"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .trim();
                if !content.is_empty() {
                    model_summary = Some((content.to_owned(), choice["finish_reason"] == "length"));
                }
            }
        }
        if cancellation.is_cancelled() {
            return None;
        }
        let content = match model_summary {
            Some((summary, false)) => summary,
            Some((summary, true)) => format!(
                "{summary}\n\n{}\n\n[Checkpoint reached its output limit. Recheck details against the chat history.]",
                previous.unwrap_or_default()
            ),
            None => format!(
                "Degraded checkpoint: model summary unavailable; verify extracted observations.\n\n{}\n\n{}",
                build_structured_conversation_summary(&removed[..historical]),
                previous.unwrap_or_default(),
            ),
        };
        let summary = format!("[conversation-summary]\n{content}\n[/conversation-summary]");
        let summary_tokens = estimate_message_tokens(&json!({"role":"system", "content":summary}));
        if !valid_summary(&summary)
            || !enough_savings(retained + summary_tokens as f64 * scale)
            || (protected_tokens + summary_tokens) as f64 * scale > window * INPUT_WINDOW_SHARE
        {
            return None;
        }
        Some(GeneratedCheckpoint {
            first_retained: start,
            first_retained_id: retained_id,
            summary,
            summarized_prompts: input
                .summarized_prompts
                .saturating_add(removed_prompts)
                .min(MAX_SUMMARIZED_PROMPTS),
        })
    }))
}
