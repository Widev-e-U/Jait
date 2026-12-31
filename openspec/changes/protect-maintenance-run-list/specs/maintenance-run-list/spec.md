## ADDED Requirements

### Requirement: Prevent caching maintenance run lists
The Rust gateway SHALL return Cache-Control private, no-store on GET and HEAD for /api/maintenance/runs, retaining existing access checks, filters and limits and returning no body for HEAD.

#### Scenario: Filter matches stored runs
- **WHEN** an authenticated client requests runs for a matching job
- **THEN** both methods return 200 with storage prohibited and GET retains the newest matching run and its output

#### Scenario: Empty list
- **WHEN** an authenticated client requests runs for an unknown job
- **THEN** both methods return 200 with storage prohibited and GET returns an empty runs array

#### Scenario: Anonymous request
- **WHEN** a caller requests a matching job without credentials
- **THEN** both methods return 401 with storage prohibited and no saved output
