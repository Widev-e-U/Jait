## Why

A chat can lose its gateway process after dispatching a terminal command. The restart dispatcher can start another provider turn while the chat's command result is still pending or missing. A tracked command can already have an owner-scoped settlement on disk, but automatic recovery does not consult it.

## What Changes

- Reconcile native terminal work from the interrupted turn before automatically resuming that chat.
- Return confirmed settlements as evidence in the owning chat. Keep automatic recovery blocked while a dispatched command has no confirmed outcome.
- Preserve the existing owner stop, attempt limits and authorization for terminal access.

## Capabilities

### New Capabilities

- `chat-recovery-terminal-work`: Check the interrupted turn's terminal work before automatic chat recovery.

## Impact

The Rust chat journal, restart claim and saved terminal results are affected. This slice implements the dispatch-before-acknowledgment scenario for native direct terminal calls under [decision 30](../define-rust-gateway-product/decisions.md#30-manage-execution-until-verified-completion-or-a-genuine-blocker) and [task completion](../define-rust-gateway-product/specs/task-completion/spec.md#requirement-recover-ongoing-work-without-duplicating-effects).
