## ADDED Requirements

### Requirement: Private pending consent lists
The Rust gateway SHALL send `Cache-Control: private, no-store` on GET and HEAD for /api/mobile/consent/pending without changing session access checks or deciding requests.

#### Scenario: Empty queue
- **WHEN** two signed-in users separately request the empty pending list
- **THEN** each GET returns 200 with an empty requests array and HEAD returns 200 without a body
- **AND** both methods carry the private no-store policy

#### Scenario: Anonymous request
- **WHEN** an anonymous client requests the pending list
- **THEN** GET and HEAD return 401 with the same cache policy and HEAD has no body
