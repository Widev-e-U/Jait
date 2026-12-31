## ADDED Requirements

### Requirement: Keep individual maintenance run responses out of caches
The Rust gateway SHALL send Cache-Control private, no-store for GET and HEAD on /api/maintenance/runs/:id, preserving access checks and returning no body for HEAD.

#### Scenario: Stored run
- **WHEN** an authenticated client requests an existing run
- **THEN** both methods return 200 with storage prohibited and GET retains the job details and stored output

#### Scenario: Unknown run
- **WHEN** an authenticated client requests a missing run
- **THEN** both methods return 404 with storage prohibited and GET reports Run not found

#### Scenario: Anonymous request
- **WHEN** a client requests a stored run without credentials
- **THEN** both methods return 401 with storage prohibited and no stored output
