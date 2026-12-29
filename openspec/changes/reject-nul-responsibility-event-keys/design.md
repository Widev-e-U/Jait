## Decision

Extend the existing Rust webhook identifier validation before event admission. Use the existing invalid-event response. Keep the existing length bound and leave shared storage and TypeScript behavior intact.

## Verification

Run the offline TypeScript webhook fixture against in-memory SQLite. Exercise both invalid identifiers with a valid token in the Rust binary fixture, then check the existing duplicate, credential, pause and private-runner assertions.
