## ADDED Requirements

### Requirement: Assistant profile list privacy
The Rust gateway SHALL send Cache-Control private, no-store on successful authenticated GET /api/assistants/profiles responses.

#### Scenario: Saved prompts
- **WHEN** the owner lists profiles after restart
- **THEN** the gateway returns the saved prompt with private, no-store

#### Scenario: Empty account
- **WHEN** another account without profiles lists profiles
- **THEN** the gateway returns an empty profiles array with private, no-store
