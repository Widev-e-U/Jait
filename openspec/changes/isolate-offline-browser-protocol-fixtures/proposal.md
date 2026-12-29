## Why

Two offline binary cases need the existing Python simulators for browser profiles and managed preview. The pinned local image lacks their interpreter. Giving tests a real engine socket would cross the isolation boundary.

## What Changes

Supply a checked Python runtime and the original simulator only to its matching offline case. Keep preview sockets short and private. Preserve every route assertion and all current migration gates.

## Impact

Only the Linux matrix harness and its regression tests change. No gateway, deployment, inventory, consent or review policy changes.
