## Why

Three route tests write executables into private fixture storage. The offline runner intentionally blocks execution there. This prevents the graph index, maintenance and simulated SSH tests from exercising the gateway.

## What Changes

Preserve the original command bytes in checked fixtures and give each exact test only its own read-only copy. Keep the existing local fixture behavior outside the offline runner.

## Impact

Rust integration fixtures and the offline runner only. Preserve every route assertion and keep the real network, host commands and deployment unavailable.
