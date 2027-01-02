## Why

The Teams sign-in handler accepts timestamp and identifier formats that the reference service rejects. Malformed requests can fall through to a normal closed or missing response.

## What Changes

Validate sign-in timestamps and optional reference IDs at the Rust route boundary. Preserve authentication, the caller's active flow, secret ownership checks, case-sensitive flow comparison and the no-store policy. Reject ambiguous duplicate fields before resolving a reference.

## Impact

Only the Rust Teams passkey request parser and new offline regression coverage change. No external accounts, sign-in or credentials are required.
