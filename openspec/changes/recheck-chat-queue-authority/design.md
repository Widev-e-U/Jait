## Context

The [cancel handler](../../../packages/gateway-rust/src/routes/chat.rs) reads the owned session before selecting a queued message. The [stop handler](../../../packages/gateway-rust/src/routes/chat_runtime.rs) checks the active owner again after promotion. The intervening queue operation reads, writes and publishes using a cached controller identity. A waiting drain and the queue readiness check look up the user but do not verify that the chat still belongs to that user. A failed start restores using only the session ID. Busy sends and direct claims also reach the queue after earlier authorization checks.

## Decision

Use a narrowly scoped active-owner predicate for the queue. Require a nonempty owner and a matching active session. Use the existing database worker and check ownership inside the transaction that reads and writes queue and consumed identities. Retain the reader fast path with the same authority check. Reuse the [queue writer](../../../packages/gateway-rust/src/routes/chat_queue.rs) inside the transaction to avoid nesting transactions. A pending steering ticket may be withdrawn only after the queue commit succeeds.

Return the existing missing-session response for denied direct requests and leave background operations idle. Keep a missing message, a changed active turn and a failed database operation distinguishable for an authorized caller. Recheck the selected project at the busy-send write after asynchronous persona selection. Preserve the existing controlled-send guard and the downstream project, persona and provider checks. Never restore an old owner's message into someone else's chat. Avoid waking the drain again if the current owner is ineligible.

## Verification

Use the [route fixture](../../../packages/gateway-rust/src/routes/chat_tests.rs) to separate initial authorization from a later archive or owner change. Compare queue bytes and consumed IDs, pending steering, stream events and provider calls after denied work. Compare the [TypeScript attachment case](../../../packages/gateway/src/routes/chat-queue.test.ts) and exercise an attached selection plus held siblings, duplicate delivery, failed writes and malformed input. Check the [isolated binary](../../../packages/gateway-rust/tests/binary_thread_turns.rs) for successful promotion and normal queue follow-up. Inspect the database and socket boundaries for disclosure.
