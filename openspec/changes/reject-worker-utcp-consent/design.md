## Decisions

Use the reserved worker identity assigned by SessionService::create_thread_execution and already checked by the chat route and consent executor. Reject it in the shared authorization check before a pending request can be created. Preserve the active local chat lookup, current owner checks, cancellation and scoped document lock.

## Verification

Use the session service to create both an active worker and a chat owned by the first user of a disposable database. Confirm that the worker would otherwise qualify as local. Observe pending changes while trying both supported caller origins in guarded and full access modes. Follow the denied attempts with the same proposal from the ordinary chat, require a single owner decision and verify the saved bytes stay unchanged.

Compare the retired handler in an offline container with fake users and discovery. Only the handler sees the synthetic session IDs. This does not establish that the full retired runtime could originate a worker request or that the Rust writer is available.
