## Why

The usage modal checks profiles individually. A slow provider can delay a combined Rust refresh, and a cached result can keep showing an expired quota or an old refresh error.

## What Changes

- Refresh supported gateway accounts and configured backends concurrently.
- Give each manual profile check direct access to its provider's refresh cache.
- Replace saved quota observations with the provider's new values and discard superseded aggregate diagnostics.

## Capabilities

### New Capabilities

- `provider-usage-refresh`: Refresh quota snapshots for individual gateway profiles and configured backends.

## Impact

Rust provider usage summaries and the usage modal's per-profile progress.
