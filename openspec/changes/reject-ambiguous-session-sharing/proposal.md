## Why

A chat owner can submit conflicting sharing choices. The reference route takes the last value, which can expose a private chat to project members.

## What Changes

Reject repeated top-level sharedWithProject fields on the Rust session sharing route before any change in visibility. Preserve the existing request and response for a single boolean.

## Capabilities

- `session-sharing` covers the owner's choice to grant or revoke access.

## Impact

Only PATCH /api/sessions/:id/share and its offline binary regression are in scope. No schema, deployment or membership changes are needed.
