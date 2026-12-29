# Confirm single-entry removal in native storage

## Why

[The Bible](../../JAIT-BIBLE.md) and [decisions 9, 16 and 18](../define-rust-gateway-product/decisions.md) require verification of outcomes within the user's authority. Native reminder and chat memory deletion currently trust the affected row count. SQLite can report one deletion even if a trigger immediately restores the same identifier. The worker already suppresses database details. Preserve that boundary.

## What changes

Verify absence of the requested ID in its original table before committing a successful deletion. Roll back on a surviving record or verification error. Keep errors generic. Exercise authorized retry and refusal paths through the chat registry and authenticated reminder handler.

## Impact

Keep existing owner, project, expiry, consent and reminder-first rules. Restrict changes to native single-entry operations. Leave external ports, bulk cleanup, original transcripts, backups and the wider permanent deletion workflow outside this change.
