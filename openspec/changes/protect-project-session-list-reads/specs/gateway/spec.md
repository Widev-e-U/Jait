## ADDED Requirements

### Requirement: Protect project session list reads

The gateway SHALL send Cache-Control with private, no-store on GET and HEAD requests for the project session list and preserve the reference status filter.

#### Scenario: An authorized user selects sessions

- **WHEN** an owner or member reads the project session list
- **THEN** return only visible sessions and include the cache directive
- **AND** use a single decoded status value or default to active when absent or repeated

#### Scenario: Access is denied

- **WHEN** a revoked member or anonymous caller reads the list
- **THEN** return 404 or 401 respectively and include the cache directive

#### Scenario: A caller checks response headers

- **WHEN** a caller uses HEAD
- **THEN** return the GET status and cache directive with an empty body
