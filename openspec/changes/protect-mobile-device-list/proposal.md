## Why
A device list can expose device names and capabilities. The isolated TypeScript handler omitted cache protection on four responses.
## What Changes
Prevent caches from storing mobile device lists and authentication failures.
## Impact
Only GET and HEAD on /api/mobile/devices change. Registry contents, registration and heartbeat behavior remain unchanged.
