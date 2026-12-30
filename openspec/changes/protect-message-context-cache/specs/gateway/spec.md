## ADDED Requirements
### Requirement: Private message context reads
The Rust gateway SHALL send Cache-Control private, no-store on successful message context reads and preserve session ownership.

#### Scenario: An owner reads visible messages
- **WHEN** an owner reads a populated or null context snapshot
- **THEN** the gateway returns the original JSON with Cache-Control private, no-store

#### Scenario: A reader lacks access
- **WHEN** a caller lacks authentication or belongs to another account
- **THEN** the gateway returns 401 or 404 respectively without exposing the snapshot
