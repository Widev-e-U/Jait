## Why

[The Rust authorization requirements](../define-rust-gateway-product/specs/action-authorization/spec.md#requirement-control-autonomy-within-authorized-boundaries) require verified authority before execution. The session override route can currently report success and approve pending requests when persisting the requested override failed. A failed clear is also reported as a successful durable change. Three manager regressions and one route regression already specify the expected failure behavior.

## What Changes

- Return the storage failure through the existing session override route.
- Keep pending requests pending when a session override cannot be enabled.
- Disable a failed clear immediately in the live gateway and retain the need to retry the clear before re-enabling.

## Capabilities

### New Capabilities

- `session-consent-persistence`: Fail closed when the Rust gateway cannot save a session consent override transition.

### Modified Capabilities

## Impact

Affects the Rust consent manager, the existing session override route, and fault coverage for persistence. Successful enable, clear and independent one-time decisions retain their response and behavior.
