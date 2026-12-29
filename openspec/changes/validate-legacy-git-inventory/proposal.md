## Why

The offline paired-device test failed on a valid branch separated from its commit ID by a Unicode space. The Rust parser also accepted padded names, uppercase IDs and empty worktree paths. Both gateways can interpret arbitrary text in the two status columns as a branch.

## What Changes

Check that a legacy branch row begins with a valid Git marker followed by a space. Parse the remaining fields using the reference whitespace and lowercase commit ID rules. Drop empty worktree paths.

## Capabilities

- Legacy Git inventory for paired devices.

## Impact

Only the legacy output parser and its regression need changes. Keep the four fixed commands and all project, device and owner checks intact.
