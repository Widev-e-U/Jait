## Why
A caller that skips schema validation can supply an unrecognized action and accidentally update a saved agent.

## What Changes
- Reject unsupported management actions before calling the profile storage port.
- Test direct calls and preserve inspection and authentication errors.

## Impact
Only invalid Rust tool calls change. Existing action names, consent and ownership checks stay intact.
