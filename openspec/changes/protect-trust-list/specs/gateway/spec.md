## ADDED Requirements

### Requirement: Prevent caching shared trust lists
The Rust gateway SHALL send Cache-Control private, no-store on successful GET /api/trust/levels responses and require authentication.

#### Scenario: Signed-in users inspect changing levels
- **WHEN** a signed-in caller reads the list before and after a fixture reset creates a trust entry
- **THEN** both responses forbid storage and the second list includes the reset state in the existing levels array

#### Scenario: Anonymous request
- **WHEN** an anonymous caller requests the trust list
- **THEN** the gateway returns 401 without trust data
