## Why

Archived project names and paths remain private. All six responses from the isolated TypeScript callback lacked cache controls.

## What Changes

Apply private, no-store to GET and HEAD on the archive list. Use the same authenticated read for both methods.

## Impact

Keep the existing account filter and JSON fields. Leave deletion, restoration and events unchanged.
