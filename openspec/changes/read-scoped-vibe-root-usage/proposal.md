## Why

Vibe can omit token usage from its prompt response even when it records the counts in its local journal. The native gateway then lacks measured usage for the turn.

## What Changes

For Linux saved Vibe accounts using the default journal location, read bounded additions to the session's root journal as a fallback for successful ACP prompts.
