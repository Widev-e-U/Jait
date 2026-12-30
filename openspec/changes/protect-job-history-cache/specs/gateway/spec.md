## ADDED Requirements
### Requirement: Private job history pages
The gateway SHALL send Cache-Control with private, no-store on successful job history pages while preserving access controls.

#### Scenario: An owner pages through history
- **WHEN** an authenticated owner requests a populated or empty page for their job
- **THEN** the gateway returns 200 with private, no-store and the original items, total, page and size

#### Scenario: Another account requests the history
- **WHEN** the job belongs to another account
- **THEN** the gateway returns 404
