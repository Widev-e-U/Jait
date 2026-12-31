## ADDED Requirements

### Requirement: Prevent caching dismissed Floor Plan findings

The Rust gateway SHALL return `Cache-Control: private, no-store` on GET and HEAD for `/api/floorplan/api/health/dismissed`. It SHALL retain the existing authentication and project selection, and HEAD SHALL return no body.

#### Scenario: Saved dismissals

- **WHEN** an authenticated client requests a project with saved dismissals
- **THEN** both methods return 200 with storage prohibited, and GET includes the saved dismissals

#### Scenario: Empty dismissal store

- **WHEN** an authenticated client requests a project with an empty dismissal store
- **THEN** both methods return 200 with storage prohibited, and GET returns an empty dismissed array

#### Scenario: Missing project

- **WHEN** an authenticated client omits the required project root
- **THEN** both methods return 400 with storage prohibited, and GET retains the project-root error

#### Scenario: Anonymous request

- **WHEN** a caller requests dismissals without credentials
- **THEN** both methods return 401 with storage prohibited and no saved findings
