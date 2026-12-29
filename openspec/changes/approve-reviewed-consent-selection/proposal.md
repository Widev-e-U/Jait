## Why

The [Jait Bible](../../JAIT-BIBLE.md#make-decisions-easy-to-review-anywhere) and [decision 39](../define-rust-gateway-product/decisions.md#39-coordinate-decisions-across-agents) require one-time approval of explicit selections whose combined effect is safe. Rust currently resolves one request at a time or approves a session queue. Neither path validates a reviewed selection as a group.

## What Changes

- Expose the reviewed revision and batch eligibility alongside eligible pending prompts.
- Resolve an explicit selection of reviewed revisions within one owned live session. Return an outcome for each selection and reuse the ordinary decision and pending-view updates.
- Start with cached native Messenger connection status checks. Require individual review for other operations until their effects, scope and aggregate resource use can be evaluated.

## Capabilities

### New Capabilities

- `reviewed-consent-selection`: Validate and resolve explicit selections of compatible, one-time consent decisions.

### Modified Capabilities

## Impact

Adds an authenticated Rust consent operation and optional pending-request fields. Existing individual decisions, approve-all and client behavior retain their current contracts.
