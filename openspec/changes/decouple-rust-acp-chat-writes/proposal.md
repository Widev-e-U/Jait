## Why

With the first chat write stalled for 22.776 seconds, the Rust gateway delivered only 65 of 66 ACP updates. The owner spent three seconds waiting for the chat receiver, then aborted a healthy prompt.

## What Changes

- Continue taking ordered provider updates while a chat write is outstanding.
- Bound pending memory, spill excess to a private per-turn file and stop on sustained overload without retrying the prompt.
- Measure queue depth, database waits and live replay fallback while preserving the existing stream format, access checks and cancellation.

## Capabilities

### New Capabilities

- `rust-acp-updates` extends the existing delivery scenarios with stalled writes and bounded spill.

## Impact

Rust ACP chat runtime, provider delivery diagnostics and stream storage. No schema or client protocol changes. Deployment is separate.
