## Why
A shared cache could retain a signed-in user's scheduled prompts and times. Six isolated TypeScript list responses omitted Cache-Control.
## What Changes
Prevent storage of Rust routine list responses, including access errors. Keep routine updates and scheduling unchanged.
## Impact
Only GET and HEAD on /api/mobile/routines are in scope.
