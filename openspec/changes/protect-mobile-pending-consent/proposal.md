## Why
Pending consent requests can contain sensitive session details. Six isolated TypeScript responses omitted Cache-Control.
## What Changes
Prevent storage of pending consent list responses, including authentication errors.
## Impact
Only GET and HEAD on /api/mobile/consent/pending change. Session checks, approval, rejection and manual write restrictions stay intact.
