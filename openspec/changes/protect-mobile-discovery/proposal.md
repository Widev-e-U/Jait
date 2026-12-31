## Why
A stored discovery response can give mobile clients an outdated gateway address or timestamp. Four isolated TypeScript responses lacked a cache policy.
## What Changes
Prevent storage of discovery responses, including origin denials.
## Impact
Only GET and HEAD on /api/mobile/discovery change. Keep the public endpoint, address formatting, origin checks and response bodies intact.
