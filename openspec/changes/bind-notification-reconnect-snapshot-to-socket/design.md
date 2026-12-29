## Context

The [notification snapshot subscription](../../../packages/gateway-rust/src/ws.rs) waits for the [owner-scoped notification lookup](../../../packages/gateway-rust/src/ws_user_authority.rs). The lookup returns saved chat notification states and user delivery records. Chat states are checked against current session access again on delivery. Connection generations restart at registration, and the final check does not compare the underlying outbound channel.

## Design

1. Reuse the snapshot socket identity used for pending questions, session waits and consent. Capture it before the lookup.
2. Check the same authenticated user, generation and outbound channel under the hub lock immediately before queueing. Retire only that socket if its queue cannot accept the message.
3. Preserve session and user delivery scope, the lookup deadline and failure handling, and the existing notification fields.

## Verification

Hold the database worker while a notification subscription is waiting. Replace the socket with a same-user connection that reuses its client ID and generation, and check that the old subscription leaves the replacement queue empty. Reauthenticate on the original channel and check the same outcome. Confirm that a fresh subscription returns saved state from the active socket and that mounted chat and Thread tests still cover authorized reconnect and foreign-session denial.
