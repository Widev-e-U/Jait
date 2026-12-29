## Why

The public matrix searches the displayed list of files and tests for a substring. A review of a different test can therefore appear to cover an interface.

## What Changes

Require the exact mapped file and test name to match one reviewed Rust test declaration. Keep private events dependent on a separate exclusion test.

## Impact

Only matrix verification and regression tests change. All existing mappings, review inputs, migration gates and runtime behavior stay intact.
