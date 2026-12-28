## Why
A repeated owner or approval key in a saved manual silently replaces the earlier value before authorization.

## What Changes
Reject duplicate JSON object keys in saved UTCP configuration before discovery, listing or revalidation. Keep the existing file intact and emit only the aggregate invalid configuration diagnostic.

## Capabilities
### Modified Capabilities
- rust-gateway-progress
