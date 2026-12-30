## Why
Messenger protocol changes currently require compiling the gateway to run unit tests. Chat writes duplicate ownership checks.

## What Changes
- Extract history and Matrix runtime into a workspace library with stable gateway imports.
- Share chat write validation and measure build cost.

## Impact
Rust workspace, internal tests and source evidence paths. No deployment or data migration.
