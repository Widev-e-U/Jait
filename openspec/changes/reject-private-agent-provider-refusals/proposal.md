## Why

A provider can return an ordinary stop and valid result JSON alongside an explicit refusal. The private runner should preserve the last successful checkpoint in this case.

## What Changes

- Reject Chat Completions replies with a nonempty refusal string at the private completion boundary.
- Keep accepting compatible replies with a missing, null, or empty refusal.
