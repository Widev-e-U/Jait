## ADDED Requirements
### Requirement: Private job detail reads
The Rust gateway SHALL send Cache-Control with private, no-store on successful individual job reads and preserve visibility rules.

#### Scenario: An owner reads a job
- **WHEN** an authenticated owner requests their scheduled job
- **THEN** the gateway returns 200 with private, no-store and the original job fields

#### Scenario: A different account requests a private job
- **WHEN** the job belongs to another account and is private
- **THEN** the gateway returns 404
