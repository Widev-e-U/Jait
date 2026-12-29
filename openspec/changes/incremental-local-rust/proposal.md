## Why

Local Rust deployments can discard incremental compilation even on repeated builds.

## What Changes

Default local deployments to debug and force incremental compilation for both Cargo profiles.

## Capabilities

### New Capabilities
- `local-rust-build` controls compilation for local Rust deployment.

## Impact

Only the local Rust deploy controller changes. CI and published builds retain their settings.
