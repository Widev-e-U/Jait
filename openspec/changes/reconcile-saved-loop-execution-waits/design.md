## Context

The [startup sweep](../../../packages/gateway-rust/src/routes/chat_loop_dispatch.rs) wakes running goals. The [command monitor](../../../packages/gateway-rust/crates/execution/src/execution/background_command_monitor.rs) tracks active watchers, settlement writes and bounded in-memory history. Its busy test returns false both for settled work and for an unknown reference. A new monitor cannot distinguish them. The dispatcher currently includes only eight recent receipt messages. The [projection](../../../packages/gateway-rust/src/runtime/chat_projection.rs) keeps up to 100 owner-bound terminal outcomes.

## Decision

1. Preserve the active and settling checks, watcher wakeups, other blocking questions, active turns and ordinary checkpoints. Look for an exact in-memory result before using restart recovery. Preserve the live result behavior for watchers without durable storage.
2. With no live entry, resolve a saved wait using the existing output-free settlement query for the active owner, chat, terminal and execution. Accept a finite exit code for completed or failed work, or an explicit timeout. Treat missing, evicted, unreadable, malformed or inconclusive evidence as unknown. Do not fetch output, trust recent notice text as proof, launch a command or infer success from an absent watcher.
3. Before any automatic review, pause only the matching running goal if the wait is unresolved. Use the existing owner and revision check, leave the reference available for inspection and explain that the command outcome needs checking. A later stop, changed goal or paused goal wins. Keep independent sessions eligible. Recheck after review and at the final authorized read before constructing a continuation. A database failure must prevent dispatch.
4. For a conclusive recovery, carry the status and exact reference once in the existing terminal context, even outside the last eight messages. Keep existing access checks for explicit inspection. Keep normal queued sends, steering, fresh interactive turns and explicit resume behavior intact.

## Verification

Exercise the actual dispatch decision with a fresh monitor and a migrated database. Include finished and failed commands, timeout, wrong identities, absent storage, eviction, cancellation, a later pause and repeated wakeups. Inspect the saved pause, provider call count and prompt for output leakage. Compare the live path with the [queued build scenarios](../../../packages/gateway/src/routes/chat-loops.test.ts). No release credit follows from these focused checks.
