## Why

After cancellation a queued send fails with a generic storage error before reaching the provider. Logging raw database errors could disclose chat content.

## What Changes

Identify failed queued request writes with a fixed local category. Keep the public error unchanged.

## Impact

Only Rust gateway diagnostics change. The queue deadline, permissions, transaction and provider behavior stay unchanged.

Account for the database worker wrapper on the actual write path.
