## Why

[The Bible](../../JAIT-BIBLE.md#respect-limits-and-preserve-continuity) and [decisions 7 and 30](../define-rust-gateway-product/decisions.md#7-give-agents-proactive-responsibilities) require accounting for combined demand before adding work. A Plan Run can call a reviewer even with no worker. The scheduler currently charges only the worker's provider. A review can therefore call an exhausted provider or exceed the owner's existing concurrency cap.

## What changes

Apply the existing Plan Run provider budget to model reviews. Defer tasks that require unavailable capacity, keep optional reviews nonblocking and recheck current usage before native model requests. Keep deterministic checks independent of model capacity.

## Impact

Only native Plan Run admission, in-memory attempt accounting and native Jait model requests change. No new settings, stored credentials, provider switching, permissions, reserve defaults or quota sources. Missing and stale data policy remains a separate decision.
