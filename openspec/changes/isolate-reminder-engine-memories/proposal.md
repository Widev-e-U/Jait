# Isolate engine memories in the reminders API

## Why

[The Bible](../../JAIT-BIBLE.md) and [decisions 4 and 9](../define-rust-gateway-product/decisions.md#4-layer-memory-and-let-users-control-access) require users to be able to inspect and remove their own memories while preserving private and unrelated records. A native list currently includes every non-chat memory without an owner check. A read or failed deletion can also prune expired entries belonging to other accounts.

## What changes

Apply owner checks before reading, expiring or deleting engine memories in the authenticated reminders API. Keep the existing behavior for owned chat entries, reminder-first deletion, response fields, filtered views and reminder export. Preserve unverifiable records in storage. Do not assign imported records to the first user who connects.

## Impact

Only the native reminder memory adapter and its tests change. An entry without a verifiable owner disappears from the private list and cannot be removed through it. The API has no migration policy for non-chat sources. A future mapping requires evidence of ownership. This work makes no claim of erasure across other stores.
