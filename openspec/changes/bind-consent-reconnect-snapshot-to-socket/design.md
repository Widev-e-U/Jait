## Context

The [pending consent subscription](../../../packages/gateway-rust/src/ws.rs) waits on the same ordering lock used by the [live consent bridge](../../../packages/gateway-rust/src/runtime/consent_ws.rs). The subscription reads session authority and builds an owner-scoped list. Client generations start again on registration, so a client ID and generation alone do not identify the original connection.

## Design

1. Capture the original user socket, outbound sender and credential generation before waiting for the consent ordering lock. Keep paired-node credentials out of this subscription. Recheck that identity after the ordering lock is acquired and again before publication.
2. Keep the existing per-session checks, virtual workflow owner and origin rules, serialization limit and delivery-time authority checks.
3. On timeout, unavailable consent state or an oversized response, retire the socket only while it is still the exact connection and credential generation that started the subscription. Preserve the existing reconnect behavior for the socket that encountered the failure.

## Verification

Drive the mounted subscription while a database ownership lookup is held. Replace the socket with an authenticated connection for the same user and reuse its logical client ID and generation. Check that the old subscription queues nothing to the replacement. Exercise the same replacement and a credential change while waiting on the ordering lock, including the timeout. Check that timeout still retires a current original socket and that ordinary and virtual consent visibility regressions pass.
