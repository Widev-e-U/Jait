## Why

The browser benchmark's synthetic checkout covers redirect and shipping
validation behavior. A bounded Rust fixture can exercise the same HTTP journey
through the native preview proxy while checking blank shipping names.

## What Changes

- Add a loopback-only checkout fixture to the Rust integration test suite.
- Check authenticated preview routing, owner isolation, redirect rewriting,
  and shipping form submission through the composed gateway.
