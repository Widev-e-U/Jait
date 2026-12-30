## Why
Secret labels and keys can reveal account details after logout.

## What Changes
Forbid caching successful authenticated secret lists.

## Impact
Only the Rust GET /api/secrets success response changes.
