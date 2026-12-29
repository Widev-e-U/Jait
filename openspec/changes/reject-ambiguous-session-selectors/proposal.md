## Why

Repeated fields in a session creation request make the requested project or device ambiguous. The JSON parser currently keeps the last value.

## What Changes

Reject repeated top-level projectId, projectPath, and nodeId fields on authenticated session creation before creating a session or project.

## Capabilities

- `session-creation` gains unambiguous routing requirements.

## Impact

The Rust POST /api/sessions JSON parser and its binary regression are affected.
