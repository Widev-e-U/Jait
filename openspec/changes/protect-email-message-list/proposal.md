## Why
A shared cache could retain inbox summaries or account errors. The isolated TypeScript message list handler omitted Cache-Control on eight GET and HEAD requests.

## What Changes
Apply the existing private read policy to the Rust email message list.

## Impact
Only the HTTP cache header changes. Mailbox access, account ownership and internal inbox caching stay unchanged.
