## ADDED Requirements

### Requirement: Private project details

GET /api/projects/:id SHALL send Cache-Control `private, no-store` without changing project visibility.

#### Scenario: Authorized read
- **WHEN** an owner or member reads an accessible project
- **THEN** return 200 with the existing permissions and visible sessions

#### Scenario: Unrelated account
- **WHEN** an unrelated account requests the project
- **THEN** return 404 without project details

#### Scenario: Anonymous request
- **WHEN** the request lacks authentication
- **THEN** return 401 without project details
