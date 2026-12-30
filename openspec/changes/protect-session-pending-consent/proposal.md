## Why
A cached session list could expose a sensitive request or show it after resolution.

## What Changes
Prevent storage of successful session pending consent reads and verify owner isolation through the offline binary.

## Impact
Only Rust response headers and test coverage change. Consent decisions, manual write restrictions and event delivery remain unchanged.
