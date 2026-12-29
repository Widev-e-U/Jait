## Why

The [Bible](../../JAIT-BIBLE.md#protect-the-person-using-jait) requires current authority before acting. [Decisions 6, 12, 16 and 18](../define-rust-gateway-product/decisions.md) require respecting scope, preserving permitted history and verifying the outcome. Restarting at an edited prompt currently checks ownership before a possible cancellation wait. The later write can act on a different owner's messages and a failed deletion can leave half an edit.

## What Changes

Recheck the active owner and project binding in the database transaction that resolves and removes the selected message suffix. Verify the removal before committing and keep prior rows on any failure. Preserve the authenticated route, selector precedence, fallback, cancellation behavior and error contracts. Track replay of discarded events separately. Editing a conversation is distinct from a request for permanent erasure.
