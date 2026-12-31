## ADDED Requirements

### Requirement: Private routine lists
The Rust gateway SHALL send `Cache-Control: private, no-store` on GET and HEAD for /api/mobile/routines without changing authorization or scheduling.

#### Scenario: Two registered users
- **WHEN** each user lists routines
- **THEN** GET returns only that user's routines with 200 and HEAD returns 200 without a body
- **AND** both responses carry the private no-store policy

#### Scenario: Anonymous request
- **WHEN** an anonymous client requests the list
- **THEN** GET and HEAD return 401 with the same cache policy and HEAD has no body
