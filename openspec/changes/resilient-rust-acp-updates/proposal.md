## Why

The Rust gateway can end a healthy ACP turn when a burst fills the queue between the provider and the chat writer. Chat currently waits for individual SQLite writes and can wait for the live HTTP client while provider updates accumulate.

## What Changes

- Batch ordered ACP updates using the Rust gateway's existing SQLite writer.
- Give bounded provider queues time to recover while keeping approval, cancellation, and provider replies responsive.
- Continue persisting ACP updates when the live client falls behind and direct the client to replay.
- Compare delivery and latency with the TypeScript gateway using the same synthetic provider workload.

## Capabilities

### New Capabilities

- `rust-acp-updates`: Ordered ACP update delivery under transient load.

## Impact

Rust ACP transport, chat runtime, and live stream delivery.
