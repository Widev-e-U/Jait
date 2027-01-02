## Decision

Use the existing synthetic accounts, local homeserver and owner command. Inspect the replacement snapshot after the delayed sync has returned. An unrelated signed-in user without a Matrix session cannot change this permission. Confirm the owner grant through the command result, notification and later snapshot. Keep the original restart while sync is blocked, including the cached message and privacy checks.

The retired service clears access on stop and restores an explicit saved grant on resume. The Rust gateway deletes the old session on disconnect and starts a fresh one with access disabled. There is no reason to carry consent between sessions or alter either implementation.
