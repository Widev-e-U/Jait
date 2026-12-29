## Why

[The Bible](../../JAIT-BIBLE.md) and [decision 30](../define-rust-gateway-product/decisions.md#30-manage-execution-until-verified-completion-or-a-genuine-blocker) require a restart to preserve authorized waits and avoid repeated side effects. An interrupted chat has a [terminal recovery check](../reconcile-terminal-work-on-chat-restart/verification.md). A finished turn can also leave a running goal waiting for a terminal execution. After a restart, the new command monitor has no entry. The saved goal can then automatically advance without knowing whether the command finished.

## What Changes

- Reconcile an explicit saved execution wait before automatic goal review and again when building the continuation.
- Use only a matching conclusive outcome for the current owner and active chat when the live execution is gone. Give the goal a bounded status reference even when newer receipts displaced it from the recent list.
- Pause the affected goal with a generic explanation if the outcome cannot be established. Preserve user control, checkpoint evidence and unrelated work.

## Impact

Rust automatic saved-goal dispatch and the existing terminal settlement reader. Preserve interactive sends, explicit resume, existing goal controls, command permissions, retention bounds and the live watcher path. No new persistence, external request or command retry.
