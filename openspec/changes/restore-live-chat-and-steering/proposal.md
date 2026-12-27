## Why

Reopening a chat can omit the reply in progress when the gateway encounters provider diagnostics in the saved stream. A screenshot can exceed the steering request or transcript limit, and Muse can cancel a concurrent steering prompt before delivering it.

## What Changes

- Match live attachment requests to the sending client by message ID.
- Restore the partial answer and resume at the snapshot's event cursor.
- Allow inline steering attachments within the chat upload budget and show filenames when image previews exceed the transcript limit.
- Keep pending guidance through a retry of an unused ACP session and deliver rejected or cancelled concurrent guidance as a follow-up when the chat is still running.

## Capabilities

### New Capabilities

- `live-chat`: Rejoin a streaming chat and deliver guidance to an active turn.

## Impact

Rust chat routes, persisted stream projection, ACP steering, and the web transcript. Deployment is separate.

Extend recovery to cover retries, burst delivery and immediate follow-ups across HTTP and WebSocket clients.
