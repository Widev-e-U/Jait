## Why

Two Agent Client Protocol (ACP) route tests write provider commands into private storage that disallows execution. Running those scripts would require changing the storage policy.

## What Changes

Mount only the commands for the selected provider test from verified, read-only copies. Preserve the existing status, login, ownership and logout checks.

## Impact

Only the test harness and fixtures change. No external provider, live token, new network path or production permission is needed.
