## Why

The offline binary verifies recovery with a matching shutdown checkpoint. A stale checkpoint for a different turn needs its own regression.

## What Changes

Exercise matching and stale shutdown checkpoints through the binary import command and compare recovery eligibility with the offline TypeScript reference.

## Impact

The comparison concerns private recovery state. Both private event exclusions remain in the interface inventory.
