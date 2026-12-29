## Why

An owner can stop a chat after a gateway restart while its interrupted turn is queued for recovery. The stop endpoint can acknowledge the request while that turn remains eligible to resume. A crash before a stopped live turn writes its terminal frame can also leave a retry eligible.

## What Changes

- Withdraw the pending retry during the existing owner stop operation.
- Prevent a recovered turn or active turn from restoring its retry after the owner has stopped it.
- Preserve owner checks, queue promotion, restart attempt limits, provider selection and the chat cancellation response.

## Capabilities

### New Capabilities

- `chat-recovery-stop`: An owner stop takes precedence over saved chat recovery.

## Impact

Rust chat stop, chat turn persistence and restart recovery tests. This implements the newer-cancellation scenario in the [task completion requirements](../define-rust-gateway-product/specs/task-completion/spec.md#requirement-recover-ongoing-work-without-duplicating-effects) and decision 30.
