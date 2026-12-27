## Why

A gateway-only build currently asks Cargo to build every utility binary in the gateway package. The main crate also compiles support code that can run independently. Both add work to local Rust development.

## What Changes

- Make the repository's gateway build command select the gateway executable.
- Extract independent code into a workspace crate with focused build and test commands.
- Preserve the full build in the native CI lane.

## Capabilities

### New Capabilities

- `rust-gateway-builds`: Focus local Rust builds on the gateway executable or a specific workspace crate.

## Impact

Rust workspace package boundaries, the local build command, and native CI build selection.

Move packaging, asset staging, shell integration, and Matrix setup binaries into a workspace package that can build without the gateway application.
Move the ACP and evaluation replay binaries to the workspace packages that own
their implementations.

Use incremental compilation for repeated local gateway executable builds when
the terminal has enough memory for a bounded build. Keep the requested Rust
toolchain, explicit resource overrides, and other Cargo workflows intact.
