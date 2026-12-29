## Why

Conflicting enabled fields can overwrite a skill preference when only the last value survives parsing.

## What Changes

Reject repeated top-level enabled fields on authenticated skill updates before changing the registry. Verify persisted behavior through the list endpoint and compare against an offline TypeScript registry.

## Impact

Single values, unknown metadata, unauthenticated callers and other skill routes retain their current behavior.
