## Why

Repeated gateway builds block the other development loop. Running offline migration cases in series adds another minute per batch. A concurrent edit can also invalidate a review while the batch is running.

## What Changes

- Combine requested library filters and isolated chat and thread checks once per build cache.
- Compile a union of matrix suites under the existing lock, copy artifacts there, then run up to four independent offline cases at a time.
- Check reviewed inputs against the snapshot and live files before accepting results.
- Keep the existing warm caches, deployment queue, native review gates and release ThinLTO. Isolate independent service tests where possible.

## Capabilities

### New Capabilities

- `rust-loop-verification` provides faster focused development checks.

## Impact

Local Rust verification tooling, tests and guidance. No new coverage credit or change to runtime behavior.
