## Why
A stale service path could still start an older Rust gateway after a restart or manual switch. A public version can identify several different local builds.

## What Changes
Make only the latest verified local Rust publication eligible. Reject older deployments and explicit Rust rollback. Keep TypeScript recovery and historical files for evidence.
