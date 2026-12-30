## ADDED Requirements
### Requirement: Private job-run details
The gateway SHALL send Cache-Control with private, no-store on successful individual job-run reads and preserve access controls.

#### Scenario: An owner reads a run
- **WHEN** an authenticated owner requests an existing run for their job
- **THEN** the gateway returns 200 with the mapped run and Cache-Control set to private, no-store

#### Scenario: Access is denied
- **WHEN** the request lacks authentication
- **THEN** the gateway returns 401

#### Scenario: No matching owned record
- **WHEN** another account owns the job or the job or run is missing
- **THEN** the gateway returns 404 with Job run not found
