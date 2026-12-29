## Context

The mounted gateway uses one manager backed by the database worker. The standalone manager checks the write before enabling an override in memory. It still returns success on writes that fail. The HTTP handler interprets success as authority to approve pending work. For a clear, the manager removes live authority before the write and currently drops the retry marker even if the storage operation fails.

## Goals / Non-Goals

Make an unsuccessful storage transition visible to the caller and preserve current safeguards. Keep the existing successful route, ownership checks, individual decisions and persisted override format. A storage outage can leave the prior durable value in place. Retry and confirm the clear before treating it as durable across restart.

## Decisions

1. Return clock and storage failures from the existing result and use the route's established error response. Apply an enable to live state only after the write succeeds.
2. Keep the live disable and its pending clear marker when the write fails. A successful retry removes the marker. Honor the existing transition lock and its rejection of overlapping or reentrant transitions.
3. Reuse the current manager and route regressions. In the TypeScript comparison fixture, verify Rust reports the injected storage error before comparing the common queue outcomes. Ordinary successful persistence and individual approval remain part of the regression run.

## Risks / Trade-offs

TypeScript historically retained a newly enabled override in memory after a storage failure. The Rust contract already excludes that behavior. Preserve the existing successful persistence contract and explicitly check the failed-write response.
