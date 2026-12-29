# Verify native memory saves

## Why

[The Bible](../../JAIT-BIBLE.md) requires users to be able to correct what Jait learns and to trust reported outcomes. [Decisions 4, 16 and 18](../define-rust-gateway-product/decisions.md) require scoped access, actual outcome checks and proportionate fixes for related defects. The current chat memory tool can return an ID and new content after a skipped insert or update.

## What changes

Check each native chat memory save against the actual stored result before acknowledging it. Roll back a failed or mismatched write and keep private information out of failure messages. Verify that a retry creates or updates the intended record.

## Impact

Keep the tool schema, consent rules, session binding, replacement policy and successful response. No new storage or access rights. This change covers explicit saves through the native chat registry. Automatic capture, general storage adapters and migration of legacy records remain separate.
