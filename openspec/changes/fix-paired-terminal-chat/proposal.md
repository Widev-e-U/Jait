## Why

The terminal picker shows internal Jait routing URLs. A returning device with an account sign-in and a saved node credential can open chat but gets HTTP 503 on its first message because the ordinary chat route only admits local projects.

## What Changes

Show model names while preserving selection IDs. Support the scoped terminal API for an existing paired node signed in as its owner. Keep older gateways and browser approvals working.

## Impact

Terminal UI, node launcher, Rust terminal authorization and regression tests. No changes to node permissions, project trust, ordinary chat admission or model routing.
