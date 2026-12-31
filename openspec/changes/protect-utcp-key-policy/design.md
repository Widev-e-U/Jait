## Approach

Use the same missing-or-false rule as public plain discovery for applyApiKeyToTools in the target snapshot. Check only the matching manual. Preserve exact snapshot comparison even when an absent value changes to false. Keep the existing owner, consent and cancellation checks.

## Verification

Exercise active and malformed values before consent and during lock contention. Include unchanged false, absent and unrelated rows. Run isolated approval and listing cases. Reverting the snapshot predicate restores previous eligibility without changing stored data.
