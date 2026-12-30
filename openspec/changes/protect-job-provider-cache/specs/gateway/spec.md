## ADDED Requirements
### Requirement: Private job provider discovery
The Rust gateway SHALL return Cache-Control with private, no-store on successful GET /api/jobs/providers/available responses and preserve account visibility.

#### Scenario: An authenticated owner loads the job picker
- **WHEN** the local catalogue responds and a CLI provider stalls
- **THEN** the gateway returns 200 with private, no-store and the available models within the existing time bound

#### Scenario: A request lacks authentication
- **WHEN** the picker is requested without credentials
- **THEN** the gateway returns 401
