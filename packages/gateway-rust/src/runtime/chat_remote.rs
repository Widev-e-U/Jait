//! Stream a paired device's provider through the native chat turn and persistence path.
use super::{chat_acp::prompt_text, chat_turn::TurnProvider};
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::{
        openai_stream::{EventSink, ParsedStream, StreamFailure},
        remote_cli::{RemoteCliProvider, StartSessionOptions, Unsubscribe},
    },
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc;

pub(super) struct RemoteModel {
    pub provider: RemoteCliProvider,
    pub options: StartSessionOptions,
    pub response_style: Option<String>,
}

/// The chat deadline or cancellation may drop the stream future at any await point.
struct RemoteTurnCleanup {
    listener: Option<Unsubscribe>,
    session: Option<(RemoteCliProvider, String)>,
}
impl Drop for RemoteTurnCleanup {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.listener.take() {
            unsubscribe();
        }
        if let Some((provider, id)) = self.session.take() {
            tokio::spawn(async move {
                let _ = provider.stop_session(&id).await;
            });
        }
    }
}

impl TurnProvider for RemoteModel {
    fn stream<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        Box::pin(async move {
            let (send, mut events) = mpsc::channel(64);
            let overflowed = Arc::new(AtomicBool::new(false));
            let overflow = overflowed.clone();
            let unsubscribe = self.provider.on_event(Arc::new(move |event| {
                if matches!(
                    send.try_send(event),
                    Err(mpsc::error::TrySendError::Full(_))
                ) {
                    overflow.store(true, Ordering::Relaxed);
                }
            }));
            let provider = self.provider.clone();
            let options = self.options.clone();
            // The desktop registers the session before acknowledging it. If chat is cancelled
            // while start is in flight, finish the bounded request before stopping that session.
            let start = tokio::spawn(async move {
                let mut cleanup = RemoteTurnCleanup {
                    listener: Some(unsubscribe),
                    session: None,
                };
                let session = provider.start_session(options).await?;
                cleanup.session = Some((provider, session.id.clone()));
                Ok::<_, String>((session, cleanup))
            });
            let (session, _cleanup) = tokio::select! {
                biased;
                _ = cancellation.wait_cancelled() => return Err(StreamFailure::Cancelled),
                result = start => result
                    .map_err(|error| StreamFailure::Other(format!("Remote provider start failed: {error}")))?
                    .map_err(StreamFailure::Other)?,
            };
            let prompt = prompt_text(&body, self.response_style.as_deref());
            let turn = self.provider.send_turn(&session.id, &prompt, None);
            tokio::pin!(turn);
            let mut parsed = ParsedStream::default();
            let mut streamed_text = false;
            loop {
                if overflowed.load(Ordering::Relaxed) {
                    return Err(StreamFailure::Other(
                        "Remote provider event backlog exceeded its limit".into(),
                    ));
                }
                tokio::select! {
                    biased;
                    _ = cancellation.wait_cancelled() => return Err(StreamFailure::Cancelled),
                    Some(event) = events.recv() => {
                        if event["sessionId"] == session.id {
                            apply_event(&mut parsed, &mut streamed_text, &sink, &self.options.thread_id, event).await?;
                        }
                    }
                    result = &mut turn => {
                        result.map_err(StreamFailure::Other)?;
                        // The peer enqueue precedes completion, but its final event can race this select.
                        while let Ok(event) = events.try_recv() {
                            if event["sessionId"] == session.id {
                                apply_event(&mut parsed, &mut streamed_text, &sink, &self.options.thread_id, event).await?;
                            }
                        }
                        if overflowed.load(Ordering::Relaxed) {
                            return Err(StreamFailure::Other("Remote provider event backlog exceeded its limit".into()));
                        }
                        parsed.finish_reason = Some("stop".into());
                        return Ok(parsed);
                    }
                }
            }
        })
    }
}

async fn apply_event(
    parsed: &mut ParsedStream,
    streamed_text: &mut bool,
    sink: &EventSink,
    session_id: &str,
    mut event: Value,
) -> Result<(), StreamFailure> {
    match event["type"].as_str() {
        Some("token" | "thinking" | "message") => {
            let kind = event["type"].as_str().unwrap();
            let Some(text) = event["content"].as_str() else {
                return Ok(());
            };
            match kind {
                "thinking" => parsed.thinking_text.push_str(text),
                "message" if *streamed_text || event["role"] != "assistant" => return Ok(()),
                _ => {
                    parsed.content_text.push_str(text);
                    *streamed_text = true;
                }
            }
            event = json!({"type": if kind == "thinking" { "thinking" } else { "token" }, "content": text});
        }
        Some("usage") => {
            parsed.usage = event.get("usage").cloned();
            return Ok(());
        }
        Some("tool.start") => *streamed_text = false,
        Some("activity" | "tool.output" | "tool.result") => {}
        Some("tool.approval-required") => {
            return Err(StreamFailure::Other(
                "Remote device requested an approval this gateway cannot relay".into(),
            ));
        }
        Some("session.error") => {
            return Err(StreamFailure::Other(
                "Remote provider session failed".into(),
            ));
        }
        _ => return Ok(()),
    }
    event["sessionId"] = json!(session_id);
    sink(event).await.map_err(StreamFailure::Other)
}
