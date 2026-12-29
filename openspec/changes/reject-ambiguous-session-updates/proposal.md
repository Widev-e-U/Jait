## Why

Repeated fields in a session update can replace the owner's intended device or model. A request can also rename the chat while silently changing its selection.

## What Changes

Reject an ambiguous update before saving any part of it. Keep the existing response for an ordinary patch.

## Capabilities

- `session-updates` covers the session name and chat selection.

## Impact

Only the Rust PATCH /api/sessions/:id handler and its offline binary regression change. No transport, database schema or deployment changes are needed.
