## ADDED Requirements

### Requirement: Session list cache protection
The Rust gateway SHALL send Cache-Control with private, no-store on successful authenticated GET /api/sessions responses while preserving owner filtering and pagination.

#### Scenario: Owner requests a limited list
- **WHEN** an owner requests one of multiple sessions
- **THEN** the gateway returns one session with hasMore true and private, no-store

#### Scenario: Other account has no sessions
- **WHEN** another account requests its empty list
- **THEN** the gateway returns no sessions with hasMore false and private, no-store
