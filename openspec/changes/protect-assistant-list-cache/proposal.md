## Why
Assistant lists return saved system prompts, so a stored response could expose private instructions.

## What Changes
Prevent caches from storing authenticated list results, including empty lists.

## Impact
Only the Rust profile collection read gains a header. Authentication, ownership, writes and JSON remain unchanged.
