## Context

An exited terminal produces a durable receipt and bounded output. The live dispatcher currently holds the only pending notification in memory. Shutdown can close that dispatcher before receipt delivery or during admission. A started follow-up already has normal interrupted-turn recovery.

## Decisions

1. Save a small reference to the owner-scoped output in the receipt transaction. Its lifetime follows output retention. Only new eligible settlements create references. Existing receipts cannot prove whether delivery succeeded.
2. Keep normal live steering and dispatch. On restart make outstanding references available to the bounded chat recovery sweep. Recheck session ownership, active status, saved loops, interrupted work and the saved provider/model at admission. Use bounded attempts and defer busy sessions.
3. Consume the reference in the same transaction that starts a synthetic turn. Only one path can commit the request. An owner's stop or a newer user request retires superseded delivery. Interrupted turns retain their existing reconciliation and retry rules.
4. Restore only settlement metadata and execution references after restart. Keep output behind authorized terminal inspection. Treat unavailable exit codes as unknown, ask the provider to verify side effects and never dispatch the command from recovery.

## Verification and rollout

Reproduce the closed dispatcher with a completed chat, a real monitored settlement and a fresh route instance. Exercise repeat startup, stop, selection, loop, cancellation, ownership, retention and ordinary live dispatch. Validate the existing interruption and steering paths. Deploy locally from the currently active source plus the fix. Rollback tolerates the additive private schema.
