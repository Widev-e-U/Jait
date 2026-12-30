## ADDED Requirements
### Requirement: Private sub-agent history responses
The Rust gateway SHALL return Cache-Control: private, no-store on successful persisted sub-agent reads and preserve session ownership checks.
#### Scenario: Owner expands a saved sub-agent
- **WHEN** the owner requests a stored sub-agent in an active session
- **THEN** the gateway returns the saved body with status 200 and Cache-Control: private, no-store
#### Scenario: Another account requests the same record
- **WHEN** another account supplies the same session and sub-agent identifiers
- **THEN** the gateway returns 404 without a sub-agent body
