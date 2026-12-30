## Why
Pending secret prompts can reveal commands and session information after logout.

## What Changes
Forbid caching successful pending secret request lists.

## Impact
Only the Rust GET /api/secrets/requests success response changes.
