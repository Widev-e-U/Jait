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
    if input.prompts.len() < 2 {
        return None;
    }
    let usage = compute_context_usage(input.messages, input.tools, window);
    let system_tokens = estimate_message_tokens(&json!({"role":"system", "content":system}));
    let mut retained_tokens = usage["total"].as_u64().unwrap_or_default() + system_tokens as u64;
    let before = retained_tokens as f64 * scale;
    let plan = compaction_plan(
        &json!({"tokens":before, "contextWindow":window, "owner":"jait"}),
        budget,
    );
    if plan["action"] != "summary" {
        return None;
    }
    let target = (plan["targetWindow"].as_f64()? * PRUNE_TARGET_RATIO).floor();
    let capacity = window * INPUT_WINDOW_SHARE;
    let enough_savings = move |after| {
        should_commit_compaction(before, after, budget) || (before >= capacity && after < before)
    };
    let mut start = 0;
    let mut retained_id = None;
    let mut removed_prompts = 0;
    // Each boundary is a persisted prompt before the current one. The final
    // boundary keeps the newest prior user turn and everything after it.
    for (removed, (boundary, id)) in input.prompts.iter().enumerate() {
        retained_tokens -= input.messages[start..*boundary]
            .iter()
            .map(|message| estimate_message_tokens(message) as u64)
            .sum::<u64>();
        start = *boundary;
        retained_id = Some(id.clone());
        removed_prompts = removed as u64;
        if removed > 0 && retained_tokens as f64 * scale <= target {
            break;
        }
    }
    let retained = retained_tokens as f64 * scale;
    if retained >= capacity || !enough_savings(retained) {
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
        let after = (retained_tokens + summary_tokens as u64) as f64 * scale;
        if !valid_summary(&summary) || after > capacity || !enough_savings(after) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db,
        routes::auth::AuthState,
        runtime::{
            chat_store::SqliteTurnStore,
            chat_turn::{TurnEvent, TurnPersistence},
        },
    };
    use axum::{Json, Router, http::StatusCode, response::IntoResponse, routing::post};

    const CORRECTION: &str = "Correction: keep the original filenames in the export.";
    const NEXT: &str = "Continue the export.";
    const WINDOW: f64 = 1600.0;

    #[tokio::test]
    async fn checkpoints_keep_original_correction_for_owner_replay() {
        for degraded in [false, true] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/v1", listener.local_addr().unwrap());
            let model = Router::new().route(
                "/v1/chat/completions",
                post(move |Json(body): Json<Value>| async move {
                    assert_eq!(body["stream"], false);
                    let prompt = body["messages"][1]["content"].as_str().unwrap();
                    assert!(prompt.contains(NEXT));
                    assert!(!prompt.contains(CORRECTION));
                    if degraded {
                        StatusCode::SERVICE_UNAVAILABLE.into_response()
                    } else {
                        Json(
                            json!({"choices":[{"message":{"content":"Prior request summarized."},
                            "finish_reason":"stop"}]}),
                        )
                        .into_response()
                    }
                }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
            let http = OpenAiHttp::configured(&url, "fixture", "session").unwrap();
            let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
            db::migrate_database(&db).unwrap();
            db.execute(
                "INSERT INTO users (id,username,password_hash,created_at,updated_at)
                 VALUES ('owner','owner','unused','1','1'),('other','other','unused','1','1')",
                [],
            )
            .unwrap();
            db.execute(
                "INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
                 VALUES('session','owner','1','1','active')",
                [],
            )
            .unwrap();
            let auth = AuthState::new(db, "fixture".into()).unwrap();
            let store =
                SqliteTurnStore::new(auth.clone(), "owner".into(), "session".into()).unwrap();
            for (prompt, reply) in [
                ("Earlier export request", "older detail ".repeat(600)),
                (CORRECTION, "I will preserve them.".into()),
            ] {
                store
                    .append(TurnEvent::User {
                        content: prompt.into(),
                    })
                    .await
                    .unwrap();
                store
                    .append(TurnEvent::Assistant {
                        content: reply,
                        thinking: String::new(),
                        tool_calls: vec![],
                    })
                    .await
                    .unwrap();
            }
            let history = store.load_history(None).await.unwrap();
            let mut messages: Vec<_> = history.messages.iter().map(TurnEvent::to_message).collect();
            let current_prompt = messages.len();
            let current = TurnEvent::User {
                content: NEXT.into(),
            };
            messages.push(current.to_message());
            let turn = store.clone().with_turn();
            turn.append(current).await.unwrap();
            let cancellation = ProcessCancellation::default();
            let checkpoint = schedule(
                &http,
                CompactionInput {
                    messages: &messages,
                    tools: &[],
                    prompts: &history.prompts,
                    current_prompt,
                    summarized_prompts: 0,
                    model: "fixture",
                },
                WINDOW,
                1.0,
                "Export assistant",
                &Value::Null,
                &cancellation,
            )
            .expect("older turn can be summarized")
            .await
            .expect("checkpoint fits alongside the correction");
            let (index, id) = history.prompts.last().unwrap();
            assert_eq!(checkpoint.first_retained, *index);
            assert_eq!(checkpoint.first_retained_id.as_ref(), Some(id));
            assert_eq!(checkpoint.summarized_prompts, 1);
            assert_eq!(checkpoint.summary.contains("Degraded checkpoint"), degraded);
            assert!(!checkpoint.summary.contains(CORRECTION));
            turn.save_history_checkpoint(checkpoint, cancellation).await;

            let owner = store.load_history(Some(128 * 1024)).await.unwrap();
            let saved = owner
                .checkpoint
                .expect("checkpoint saved for the active owner");
            let replay: Vec<_> = owner.messages[saved.first_retained..]
                .iter()
                .map(TurnEvent::to_message)
                .collect();
            assert_eq!(replay, messages[*index..]);
            assert_eq!(replay[0], json!({"role":"user","content":CORRECTION}));
            assert_eq!(
                replay.last().unwrap(),
                &json!({"role":"user","content":NEXT})
            );
            let foreign =
                SqliteTurnStore::new(auth.clone(), "other".into(), "session".into()).unwrap();
            assert!(foreign.load_history(Some(128 * 1024)).await.is_err());
            auth.shutdown().await.unwrap();
            server.abort();
        }
    }

    #[tokio::test]
    async fn checkpoint_declines_single_prior_turn_or_oversized_retained_suffix() {
        let http = OpenAiHttp::configured("http://127.0.0.1:1/v1", "fixture", "session").unwrap();
        let cancellation = ProcessCancellation::default();
        let messages = [
            json!({"role":"user", "content":"A prior request"}),
            json!({"role":"user", "content":CORRECTION}),
            json!({"role":"assistant", "content":"x".repeat(5_500)}),
            json!({"role":"user", "content":NEXT}),
        ];
        let prompts = [(0, "earlier".to_owned()), (1, "recent".to_owned())];
        for boundaries in [&prompts[1..], &prompts[..]] {
            let checkpoint = schedule(
                &http,
                CompactionInput {
                    messages: &messages,
                    tools: &[],
                    prompts: boundaries,
                    current_prompt: 3,
                    summarized_prompts: 0,
                    model: "fixture",
                },
                WINDOW,
                1.0,
                "Export assistant",
                &Value::Null,
                &cancellation,
            );
            assert!(checkpoint.is_none());
        }
    }
}
