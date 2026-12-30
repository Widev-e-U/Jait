## ADDED Requirements

### Requirement: Assistant profile detail privacy
The Rust gateway SHALL return Cache-Control private, no-store on authenticated GET /api/assistants/profiles/:id lookups for both successful and missing results.

#### Scenario: Owner reads persisted data
- **WHEN** the owner reads a saved profile after restart
- **THEN** the gateway returns 200 with the saved profile and private, no-store

#### Scenario: Foreign or missing profile
- **WHEN** a different account reads the profile or its owner reads it after deletion
- **THEN** the gateway returns the same 404 error with private, no-store in both cases
