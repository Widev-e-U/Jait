## Decisions

Check the raw address in the proposed row before building the preview. Reject literal whitespace, Unicode control and format characters, and backslashes. Do not repair input, decode percent escapes or rewrite an accepted address. Retain the current size limit and the existing plain GET restrictions.

## Verification

Compare synthetic addresses through the offline reference handler with a disposable configuration and fake discovery. Exercise an active owner and the real one-time consent manager in Rust. Rejection must leave no pending decision and create no manual. For an ordinary address and an encoded space, inspect the exact preview, approve it once and validate the guarded candidate without publishing it. Keep the existing binary test for the unmounted writer.
