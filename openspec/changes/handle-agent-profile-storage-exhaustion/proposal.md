# Report agent profile storage exhaustion

## Why

Decision 7 requires agent creation to stop cleanly when its destination lacks usable storage. The existing Rust save transaction rolls back failed writes, but the authenticated profile route and mounted agent tool report the same generic failure for a full store and for unrelated errors. [Decision 7](../define-rust-gateway-product/decisions.md#insufficient-disk-space-during-agent-creation)

## What changes

Report a storage capacity failure through both profile save entry points when SQLite reports that it cannot complete the write because the destination is full. Keep authorization and profile validation in the existing save path. A retry after capacity becomes available goes through the same checks, and any cleanup requires its own authorization.
