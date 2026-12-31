## Why

The required release tests still run the retired TypeScript gateway through the workspace suite and the browser command. This blocks a release that follows the repository guidance.

## What Changes

- Test the active Rust gateway before version edits. Keep client, shared library, workflow and deployment tests.
- Exercise the native browser implementation with a real, isolated Chromium page.
- Keep the regular CI checks and release commands aligned. Preserve version ownership, the interface inventory, release commits and publication.

## Continuous integration

Keep native tests, interface drift detection and the saved coverage baseline guard automatic. Make the historical gateway comparisons and their evidence audit manual GitHub workflow runs. Run the existing browser smoke scenarios against a Rust backend with an isolated state directory.

## Release blockers

Repair existing failures exposed by the mandatory Rust suite in a separate commit. Keep production changes limited to confirmed regressions. Use current schemas and permissions in fixtures without relaxing access checks.
