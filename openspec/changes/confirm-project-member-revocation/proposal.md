# Confirm project membership revocation

## Why

[The Bible](../../JAIT-BIBLE.md) and [decisions 4, 6, 16 and 18](../define-rust-gateway-product/decisions.md) require honoring access boundaries and checking the result of an action. Shared chats and project memories depend on current project membership. The owner route can report success when SQLite skips the requested removal or restores the membership before commit.

## What changes

Check that the requested membership is absent before committing. Keep retries safe when the member is already absent. Preserve the active project, owner and self-removal checks, the HTTP response shapes and unrelated memberships. No new grants, changes to sharing defaults or deletion of chat history.
