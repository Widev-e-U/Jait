## Why

[The Bible](../../JAIT-BIBLE.md) and [decision 30](../define-rust-gateway-product/decisions.md#30-manage-execution-until-verified-completion-or-a-genuine-blocker) require authorized work to continue across checkpoints within hard limits. The isolated notification run exposed an arithmetic panic when a continuous chat passed the first round's tool allowance. That loses the terminal response and leaves completion uncertain.

## What changes

Use the coordinator's selected call allowance for both direct and nested tool admission. Keep bounded turns cumulative. Verify automatic continuation through the saved-settings route and retain the bounded route's live, replay and notification assertions.

## Impact

Only native turn accounting, local fixtures and documentation change. Preserve authority checks, cancellation, provider choice, history limits, execution deadlines and all existing hard caps.
