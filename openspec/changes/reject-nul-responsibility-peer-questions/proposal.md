## Why

The responsibility runner rejects embedded NUL in a result or checkpoint. It can still save a question containing NUL as a peer's task, allowing invalid text to cross the persistent handoff boundary.

## What Changes

Validate every peer question before the runner saves the result, checkpoint or any child question. Valid questions keep the existing recipient, depth and transaction checks.
