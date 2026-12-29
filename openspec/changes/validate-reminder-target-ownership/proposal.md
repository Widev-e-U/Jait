# Check reminder targets at the time of writing

## Why

The [Bible](../../JAIT-BIBLE.md) requires current authority and separate private and project knowledge. [Decisions 4 and 6](../define-rust-gateway-product/decisions.md#4-layer-memory-and-let-users-control-access) apply even when the caller can edit a personal record. The native reminder API checks a new reminder's project and chat separately before saving. Later edits can attach another user's project or chat without any target check. The schema accepts those identifiers. This creates unauthorized associations even though the reminder itself remains owner-filtered.

## What changes

Enforce the existing creation rules for newly supplied associations on both creation and editing. Verify native targets together with the write. Reject foreign and missing targets identically. Keep clearing and omission, valid edits, existing status and content validation, and owner-first lookup intact.

## Impact

Only reminder HTTP writes and their tests change. Existing records stay untouched until edited. No automatic repair, sharing changes, new session-to-project constraint or migration. A previously accepted link to a foreign or nonexistent record now gets the same missing response as creation.
