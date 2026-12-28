## Context

The HTTP viewer routes authenticate callers and then update the project's custom-flow list. The Rust service separates reading from writing, so another request can use the same starting list while a write is pending.

## Decisions

Hold a project-specific lock from reading the list until completing the persistence operation. Use the existing resolved project path as the key. Preserve the existing request and response shapes, flow timestamps, and errors, and keep the lock registry limited to active users of a lock.

Use the bundled Node viewer as the offline reference for save, replace, delete, and read behavior. Verify concurrent updates against the authenticated Rust binary in a synthetic project.
