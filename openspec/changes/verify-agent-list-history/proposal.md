## Why
Saved agent JSON may carry stale history. The mapped list test checks visibility but does not detect stale or foreign checks.

## What Changes
Extend the authenticated thread route fixture with conflicting history and compare it with the offline reference.

## Impact
Only Rust integration assertions and review evidence change. Keep route mappings, access controls and migration gates intact.
