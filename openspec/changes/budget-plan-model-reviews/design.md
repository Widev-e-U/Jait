## Current behavior

[Claim](../../../packages/gateway-rust/src/services/plan_runs.rs) checks one selection through the [provider budget](../../../packages/gateway-rust/src/services/plan_runs/quota.rs). [Verification](../../../packages/gateway-rust/src/services/plan_worker.rs) executes deterministic gates before invoking the [reviewer](../../../packages/gateway-rust/src/services/plan_worker/agent.rs). The TypeScript scheduler also selects a worker key. A check-only task with a review has model demand even though its worker does not.

## Approach

1. Derive the native backend from the selected model's routed instance, explicit backend or owner settings using the same precedence as resolution. Keep ACP selection intact. Track one slot per distinct provider per active attempt because gates are serial. Hold reservations until the existing active attempt cleanup, including cancellation. Do not retain settings or secrets in the reservation.
2. Check required reviewers in the claim transaction before any attempt is consumed. Check optional reviews without setting the scheduler wait flag on their behalf. Omit an unavailable optional reservation. Do not change gate order or scope. The existing wake and quota retry handle deferred required work.
3. At the existing authority check before each native model request, including retries, require a reservation for the resolved backend and recheck the owner's exhaustion window. Reuse existing missing-snapshot behavior. A required capacity loss after claim leaves an interruption for inspection because earlier steps may have run. Optional capacity loss records a failed optional gate. Keep halt, changed settings, dependency and cancellation checks authoritative. No restriction here can retract a request already sent.

## Tradeoffs and limits

Reserving a reviewer early can reduce concurrency even if a deterministic gate later fails. It avoids starting work known to need an unavailable reviewer and avoids waiting with a workspace lock. Provider limits remain scoped to this scheduler and owner. This change does not implement a global forecast, change ACP execution, or select a substitute model.
