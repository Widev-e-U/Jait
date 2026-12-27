## Why

The Rust gateway can recover a chat after a crash. During a graceful redeploy, it can shut down a resource the chat is using before it marks the turn as interrupted. The resulting error closes the recovery record.

## What Changes

- Mark active chats for restart before shutting down their resources.
- Recover chats promptly with a wider, bounded admission window than the TypeScript gateway.
- Verify graceful redeploy, abrupt death, and admission concurrency with an isolated gateway and a local model fixture.

## Impact

Rust chat shutdown and startup recovery. Existing databases and HTTP clients require no migration.
