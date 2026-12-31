## Why
A cached active session list can disclose private conversation metadata. Six offline TypeScript responses lacked a cache policy.
## What Changes
Prevent storage of mobile OS tool session lists and authentication failures.
## Impact
Only GET and HEAD on /api/mobile/os-tool/sessions change. Session selection, authentication and payloads stay the same.
