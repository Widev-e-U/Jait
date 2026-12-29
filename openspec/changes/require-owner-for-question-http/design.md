## Context

The [HTTP question routes](../../../packages/gateway-rust/src/routes/user_questions.rs) already derive the caller from authentication. The [input registry](../../../packages/gateway-rust/src/services/input_requests.rs) permits ownerless internal entries. The [WebSocket pending snapshot](../../../packages/gateway-rust/src/ws.rs) already filters such entries out before delivery.

## Design

1. List only entries explicitly owned by the authenticated user. Apply the same rule with and without a session query.
2. Enforce the explicit owner at the existing atomic resolution point for submit and cancel. Treat an ownerless entry like an unavailable request in the HTTP response. Keep the existing foreign-owner and already-resolved responses.
3. Preserve trusted in-process wait, cancellation and timeout behavior and the separate API-key request flow. Continue emitting one resolution for each accepted question answer.

## Verification

Exercise authenticated HTTP listing and action routes against owned, foreign, ownerless and blank-owner entries. Verify that late replies cannot overwrite or repeat an accepted answer. Check that internal cleanup can still retire the ownerless fixtures and that the WebSocket listing remains owner scoped.
