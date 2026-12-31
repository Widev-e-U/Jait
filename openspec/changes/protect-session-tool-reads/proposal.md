## Why

Session lists and status responses carry user-specific data. A cached missing result can also conceal a later change in access.

## What Changes

Send private, no-store on GET and HEAD for the session list and status tool endpoints, including unsuccessful reads.

## Impact

Only the two Rust HTTP routes and their binary coverage change. Preserve authorization, payloads, status codes and all other routes.
