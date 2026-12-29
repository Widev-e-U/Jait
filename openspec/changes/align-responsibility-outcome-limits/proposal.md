## Why

The [saved-agent dispatch checks](../recheck-agent-responsibility-dispatch/verification.md) exposed a mismatch in what the two gateways accept as a completed responsibility. A valid result with 6,001 emoji fails in Rust and succeeds in the reference service. Decisions 1–3 require observable compatibility. Decision 16 and the [Bible](../../JAIT-BIBLE.md) require following work through to a verified result.

## What Changes

Match the existing service limits for the result, checkpoint note and peer questions in a completed responsibility. Keep access, question routing, wait bounds, activity preview size and atomic checkpoint semantics. Leave other input schemas and provider budgets unchanged.

## Impact

Affects the Rust outcome validator and the comparison fixture. No schema, deployment or provider changes.
