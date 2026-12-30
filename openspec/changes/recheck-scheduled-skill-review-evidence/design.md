## Approach

Use the existing completed delivery selector with an exact Thread identifier at the end of the scheduled review. Require the current source session, completion, and ordered excerpt to match what was sent. The owner and project checks still apply. A newly completed Thread does not invalidate a different source that remains eligible.

Perform the source, project and tool checks, duplicate detection and proposal insert inside one gateway database transaction. A result without a proposed change also needs current evidence before it can count as a completed review. Keep the bounded excerpt in memory for the comparison and retain the established result and proposal fields. Route accepted proposals through the existing base and content checks, review decision and publication flow.

## Verification

Run the regression through the scheduled reviewer with a local model fixture that can hold its reply while the source changes. Confirm that edits and project reassignment prevent proposals, that stale no-change results cannot mark a Thread reviewed and that a current result still enters owner review. Inspect the transaction and verify existing manual proposal and reversal behavior.

The adopted source requirements are in [Decisions 35 and 36](../define-rust-gateway-product/decisions.md#35-turn-verified-experience-into-better-workflows) and the [continuous improvement specification](../define-rust-gateway-product/specs/continuous-improvement/spec.md#requirement-reuse-lessons-within-authorized-contexts).
