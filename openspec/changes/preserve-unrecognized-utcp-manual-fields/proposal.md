## Why

A plain manual replacement cannot describe or reproduce fields beyond the saved UTCP configuration schema. The offline reference lost the target's extra fields while leaving a neighboring manual intact. Showing only the new configuration for approval does not explain that loss.

## What Changes

Decline replacement of a matching manual with unrecognized top-level fields before requesting approval and again under the commit lock. Keep all existing constraints on known settings and unrelated rows.

## Impact

Only the unmounted Rust staging path changes. The public manual writer remains disabled. No changes to listing, discovery, network policy or handling of existing tool approvals.
