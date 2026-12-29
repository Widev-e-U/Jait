//! Limit the model's working set while reading the append-only journal.
//! Transcript reads and explicit full-history loads never use a model budget.
use super::{Error, ReplayCheckpoint, TurnEvent, TurnHistory};
use crate::{
    runtime::{
        chat_history_import::Checkpoint,
        chat_turn::{HistoryValidator, json_encoded_len},
    },
    tools::request_context::ToolExcerptSource,
};
use std::{collections::VecDeque, sync::Arc};

struct Entry {
    event: TurnEvent,
    prompt: Option<String>,
    tool_source: Option<ToolExcerptSource>,
    bytes: usize,
}

pub(super) struct ReplayWindow {
    entries: VecDeque<Entry>,
    bytes: usize,
    budget: Option<usize>,
    omitted: bool,
    prefix: HistoryValidator,
    history: TurnHistory<TurnEvent>,
    saved: Option<Checkpoint>,
    omitted_anchor: bool,
}

impl ReplayWindow {
    pub(super) fn new(
        mut history: TurnHistory<TurnEvent>,
        budget: Option<usize>,
        saved: Option<Checkpoint>,
    ) -> Result<Self, Error> {
        let messages = std::mem::take(&mut history.messages);
        let mut prompts = std::mem::take(&mut history.prompts).into_iter().peekable();
        let mut window = Self {
            entries: VecDeque::new(),
            bytes: 0,
            budget,
            omitted: false,
            prefix: HistoryValidator::default(),
            history,
            saved,
            omitted_anchor: false,
        };
        for (index, event) in messages.into_iter().enumerate() {
            let prompt = prompts.next_if(|(at, _)| *at == index).map(|(_, id)| id);
            window.push(event, prompt, None)?;
        }
        Ok(window)
    }

    pub(super) fn push(
        &mut self,
        event: TurnEvent,
        prompt: Option<String>,
        tool_source: Option<Arc<str>>,
    ) -> Result<(), Error> {
        let (bytes, tool_source) = if self.budget.is_some() || tool_source.is_some() {
            let message = event.to_message();
            let bytes = if self.budget.is_some() {
                json_encoded_len(&message)? + 1
            } else {
                0
            };
            let source = tool_source.and_then(|id| ToolExcerptSource::from_message(id, &message));
            (bytes, source)
        } else {
            (0, None)
        };
        self.entries.push_back(Entry {
            event,
            prompt,
            tool_source,
            bytes,
        });
        self.bytes += bytes;
        let Some(budget) = self.budget else {
            return Ok(());
        };
        // Leave room for the incoming prompt, tools, and response. The final
        // encoded request still has its own exact byte and token checks.
        while self.bytes > budget / 2 || !self.prefix.complete() {
            // Preserve the single-message admission check for an oversized
            // prompt. Never send a tool result without its assistant call.
            if self.entries.len() == 1 && !self.omitted && self.prefix.complete() {
                break;
            }
            let Some(entry) = self.entries.pop_front() else {
                break;
            };
            self.prefix
                .observe(&entry.event.to_message())
                .map_err(|_| "Invalid stored tool history")?;
            self.omitted = true;
            self.bytes -= entry.bytes;
            if let (Some(saved), Some(id)) = (&self.saved, entry.prompt) {
                self.omitted_anchor |= id == saved.first;
            }
            if let TurnEvent::Tool { name, result, .. } = entry.event
                && name == "todo"
                && result.ok
                && let Some(items) = result.data.as_ref().and_then(|v| v["items"].as_array())
            {
                self.history.prefix.todos = items.clone();
            }
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<TurnHistory<TurnEvent>, Error> {
        let history = &mut self.history;
        history.prefix.tool_ids = self
            .prefix
            .finish()
            .map_err(|_| "Incomplete stored tool history")?;
        if self.omitted {
            history.messages.push(TurnEvent::HistoryCheckpoint {
                content: "Earlier messages were omitted from model context. The full conversation remains in chat history.".into(),
                first_retained_id: None,
            });
        }
        for entry in self.entries {
            if let Some(id) = entry.prompt {
                history.prompts.push((history.messages.len(), id));
            }
            if let (Some(source), TurnEvent::Tool { tool_call_id, .. }) =
                (entry.tool_source, &entry.event)
            {
                history.tool_sources.insert(tool_call_id.clone(), source);
            }
            history.messages.push(entry.event);
        }
        // A saved checkpoint is usable only if its owner-bound anchor was
        // actually present. Keep the omission notice for a gap after it.
        if let Some(saved) = self.saved
            && !history.messages.iter().any(|event| {
                matches!(event, TurnEvent::HistoryCheckpoint { content, .. } if *content == saved.summary)
            })
        {
            let first = history.prompts.iter().find(|(_, id)| *id == saved.first)
                .map(|(index, _)| *index)
                .or_else(|| self.omitted_anchor.then_some(0));
            if let Some(first_retained) = first {
                history.checkpoint = Some(ReplayCheckpoint {
                    first_retained,
                    first_retained_id: saved.first,
                    summary: saved.summary,
                    summarized_prompts: saved.summarized_prompts,
                });
            }
        }
        Ok(self.history)
    }
}
