## ADDED Requirements

### Requirement: Prevent storage of the last active session

The Rust gateway SHALL return Cache-Control private, no-store on successful GET /api/sessions/last-active responses.

#### Scenario: An owner has a session
- **WHEN** an authenticated owner looks up their last active session
- **THEN** the gateway returns 200 with that session and forbids storage

#### Scenario: A different owner has no session
- **WHEN** another authenticated owner without sessions uses the same URL
- **THEN** the gateway returns 200 with a null session and forbids storage
