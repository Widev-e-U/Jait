## Observed order

The [reference subscription](../../../packages/gateway/src/ws.ts) lists and sends synchronously. The [web receiver](../../../apps/web/src/hooks/useUICommands.ts) handles saved user deliveries with a payload as notifications and those without one as dismissals. The [Rust subscription](../../../packages/gateway-rust/src/ws.rs) already pins the requesting socket, but a completed lookup may sit unpolled while another connection marks an item read and publishes its clearance.

## Decision

Follow the existing Thread registry ordering pattern in [WebSocket authority](../../../packages/gateway-rust/src/ws_user_authority.rs). On the same database worker used by read acknowledgements, construct the current owner snapshot and invoke one synchronous enqueue callback before returning from that job. Retain the [original socket checks](../bind-notification-reconnect-snapshot-to-socket/design.md), delivery scope and final access validation. Serialize outside the hub lock. Use a weak hub reference and a nonblocking send. Hold no transaction across queueing and perform no network or other database work under the lock.

Bound the whole operation by the existing timeout. Suppress expired or abandoned callbacks, even when a database job is already running. A failed lookup sends nothing. A full outbound queue retires only the original matching socket.

## Alternatives and limits

A second lookup after awaiting would have the same ordering gap. A protocol sequence number would require client changes. This change orders snapshot enqueue against subsequent jobs on the same writer. It cannot retract a notification already received or order unrelated external providers.

## Verification

Hold the database worker, start a real subscription and release the worker without polling the subscription again. Clear a saved chat and a user delivery through normal authenticated messages from a different owner device. Check the recipient queue before and after resuming the subscription. Check fresh read state, failed and expired lookups, replacement, reauthentication, foreign denial and existing isolated reconnect cases.
