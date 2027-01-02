## Why

The Network panel no longer calls a node's health endpoint directly. The old NodeDetail review therefore blocks the entire inventory. The panel still requests topology and deployment, while the registered scan route still has an independent server contract.

## What Changes

Retire only the absent dynamic request from the active client review list. Preserve its exact expression in a regression that rejects its return without review. Keep all gateway interface rows and their binary evidence, including scan.

## Impact

The Rust migration inventory and tests change. There are no UI, runtime, network access or deployment changes.
