## Why

A provider can return valid JSON text and mark the same reply as filtered or cut short. The private runner should discard such a reply before its text can become a stored result or checkpoint.

## What Changes

- Reject filtered and token-limited completion replies at the private completion boundary.
- Keep accepting complete replies and compatible replies that omit a finish reason.
