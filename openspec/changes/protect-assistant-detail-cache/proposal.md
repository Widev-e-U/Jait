## Why
Assistant profiles can contain system prompts. A cached miss could also hide an existing profile from its owner.

## What Changes
Prevent storage of successful and missing authenticated assistant profile detail responses.

## Impact
Only the Rust detail read changes. Preserve authentication, owner filtering, status and JSON.
