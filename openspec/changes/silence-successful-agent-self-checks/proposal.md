## Why

Routine agent self-checks interrupt the owner even when no error occurred.

## What Changes

Send automatic finish notifications for self-check threads only on error.

## Impact

Rust gateway thread notifications. Ordinary thread alerts and recorded activity stay unchanged.
