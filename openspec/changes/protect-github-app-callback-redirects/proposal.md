## Why

GitHub App callbacks can redirect to a URL containing an agent identifier and a setup result. The response has no explicit instruction against storage.

## What Changes

Send Cache-Control: no-store on callback redirects. Preserve the existing status, destination and state checks.

## Impact

Only the Rust GitHub App callback redirect headers change. No change to setup authority, outbound requests or public manual writes.
