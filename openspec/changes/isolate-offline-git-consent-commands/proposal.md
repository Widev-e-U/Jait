## Why

The GitHub authorization and destination consent tests create wrappers next to writable logs. The offline runner correctly denies execution there.

## What Changes

Bind verified read-only commands for the two exact tests. Keep the Git executable for local setup, command receipts and the simulated remote responses separate. Preserve every owner, network consent and destination assertion.

## Impact

Only the offline tests and runner change. No real remote connections, token lookups or production policy changes.
