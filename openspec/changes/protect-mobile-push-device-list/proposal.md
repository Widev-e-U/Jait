## Why
A shared cache could retain a signed-in user's device identifiers. Six isolated TypeScript list responses omitted Cache-Control.
## What Changes
Prevent storage of Rust device list responses, including access errors. Keep registration, delivery and deletion unchanged.
## Impact
Only GET and HEAD on /api/mobile/push-devices are in scope.
