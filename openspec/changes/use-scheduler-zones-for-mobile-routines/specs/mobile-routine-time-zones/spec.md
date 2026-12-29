## ADDED Requirements

### Requirement: Accept bundled time zones for owned mobile routines

The gateway SHALL accept named time zones supported by its bundled scheduler when creating or updating an authenticated mobile routine without requiring system zone files. It SHALL preserve UTC defaults, existing system lookups for valid names, owner isolation and rejection of invalid input before job mutation.

#### Scenario: An owner schedules a morning routine in a minimal installation

- **WHEN** an authenticated owner saves a morning routine at 06:45 in Europe/Berlin without system zone files
- **THEN** the gateway stores the named zone and local cron under that owner
- **AND** an update without a zone uses UTC on the same job and another user cannot list that job

#### Scenario: Invalid zone input cannot modify a routine

- **WHEN** a caller supplies an unknown zone, empty path segment or traversal
- **THEN** the gateway returns the existing invalid time zone error without creating or changing a job

#### Scenario: Authentication is required

- **WHEN** an unauthenticated caller tries to save a routine
- **THEN** the gateway rejects the request before accessing the caller's jobs
