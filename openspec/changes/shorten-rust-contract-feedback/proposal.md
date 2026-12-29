## Why

Native reference reviews wait repeatedly for the same Rust build lock. Independent coverage and interface checks also rebuild the gateway. Editing provider usage currently requires compiling the gateway to run the focused unit tests.

## What Changes

- Build the requested native suites once and run their executables serially inside the same queue admission.
- Run the coverage and interface commands from an independent locked Cargo package.
- Move usage helpers and their tests to the existing providers package while preserving gateway imports.
- Give focused provider library tests a dedicated build target and lock so gateway reviews cannot block their execution.

## Capabilities

### New Capabilities

- `rust-contract-feedback` reduces Rust verification delays without changing which checks must pass.

## Impact

Contract runners, Cargo manifests and test evidence, provider module ownership and native source paths. Production release and deployment settings stay unchanged.
