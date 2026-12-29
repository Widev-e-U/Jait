## Why

Scheduling tests depend on an inert workspace fixture that never integrates a
branch and returns clean scope results even after another caller edits a result.

## What Changes

Exercise independent workspace fixture results for two callers and compare the
Rust test double with the existing TypeScript test double.
