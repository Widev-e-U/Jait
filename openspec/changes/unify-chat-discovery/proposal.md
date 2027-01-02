## Why

Jait answered a question about all the user's machines with a list of connected desktops. That lookup leaves out saved servers and other connections. Chat also advertises some actions that the current turn cannot call and gives workers instructions to search for skills without providing a reader.

## What changes

- Give chat a read-only view of the existing Network inventory. Distinguish a known address, an observation, an authenticated operation and a current device permission.
- Use the caller's tool bindings for discovery, describe direct actions accurately and explain missing actions. Allow filtering by the categories returned by the tool list.
- Make enabled skills searchable and readable under the same restrictions as automatic selection. Route ordinary machine questions to the built-in workflow.
- Exercise the original questions through the native gateway and the provider bridge.

## Impact

The Rust gateway, shared navigation data and bundled workflow instructions change. No new database, scan, background task, credential access, remote action or deployment to a paired machine is part of inventory lookup.

The existing chat catalog and visual catalog also consume the shared definitions. Keep those views consistent when an action is missing or available only through another binding.
