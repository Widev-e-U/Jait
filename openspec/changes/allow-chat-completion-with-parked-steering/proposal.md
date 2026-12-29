## Why

Decision 22 preserves completion notifications. The Rust gateway currently suppresses a completed chat’s notification whenever its queue contains an entry. Deferred steering entries are parked for a particular turn and cannot start another turn automatically. They can stay in the queue after that turn ends, hiding later completion notifications. The reference gateway excludes these entries when deciding whether unrelated queued work is still waiting.

## What Changes

- Exclude parked steering entries from the chat completion notification’s queue check.
- Keep ordinary queued work and existing notification authorization, preview and delivery behavior.

## Impact

- The Rust chat completion notification sink and its scenario tests.
