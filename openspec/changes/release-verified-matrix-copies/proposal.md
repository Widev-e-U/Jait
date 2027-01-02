## Why

Each offline test batch copies the gateway and selected test executables into
private storage. A few days of successful runs can leave hundreds of GiB in
temporary copies before ordinary cleanup runs.

## What Changes

Release a batch's private executables after it passes its checks and writes
the verified report. Preserve failed or pinned batches, build caches, input
lists, case logs and reports. Keep the existing cleanup schedule and age.

## Impact

Only the Linux test runner and local project cleanup are affected. The managed
gateway and its runtime and rollback directories stay separate.
